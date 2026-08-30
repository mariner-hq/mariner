# Architecture Decisions

## ADR-000: Toolchain convention
Cargo only, stable channel. No nightly features without a new ADR.
Run `cargo fmt --all` before every commit.

------------------------------------------------------------------------

## ADR-001: Workspace structure
Cargo workspace, three crates:
  crates/core    -- package `mariner-core`, scanning, metadata, library domain model
  crates/api     -- Axum HTTP layer, streaming, OpenAPI
  crates/mariner -- binary crate, wires everything into one executable
Single binary output is the north star -- `cargo build --release` at the
workspace root must produce one runnable artifact. Nothing gets a second
binary target without a new ADR.

> **Naming note**: The `crates/core` directory's *package* name is
> `mariner-core`, not `core`. A crate named `core` shadows Rust's standard
> `::core` library in doc-test compilation and breaks macros that generate
> absolute paths like `::core::fmt::...` (e.g. `thiserror`). Always refer to
> this crate as `mariner-core` in dependency declarations.

------------------------------------------------------------------------

## ADR-002: Web framework -- Axum
Chosen over Actix-web for tighter tokio/tower integration (needed for
streaming middleware and range-request handling) and a smaller macro
surface area to reason about. Revisit only via a new ADR, not ad hoc
inside a task.

------------------------------------------------------------------------

## ADR-003: Database -- SQLite via sqlx
- Metadata store: SQLite (single-file, matches the single-binary /
  low-footprint goal)
- Query layer: sqlx, compile-time checked queries where the query is static
- Migrations: sqlx-cli migrations in `migrations/`, applied on startup
- No ORM (Diesel, SeaORM) -- sqlx's macro-checked raw SQL keeps `core`
  lightweight and avoids introducing a second query DSL

------------------------------------------------------------------------

## ADR-004: Direct-play-first scope
Phase 1 ships headless scanning + direct play only. No transcoding, no
hardware acceleration, no Live TV/DVR. Do not scope-creep a task into
Phase 2 territory without updating `.agents/tasks/TASKS.md` first.

------------------------------------------------------------------------

## ADR-005: Metadata providers as a pluggable interface
Every metadata source implements one common provider trait in `core`.
New providers are additive; never special-case one provider's shape into
core scan/library logic.

------------------------------------------------------------------------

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

- **4xx (client errors):** expose the full error detail in `message` --
  it's actionable and safe to share.
- **5xx (server errors):** log the full detail server-side, return a
  generic `"internal server error"` message -- never leak SQL strings,
  filesystem paths, or schema details over the wire.
- **No handler invents its own error response.** Every handler returns
  `Result<Json<T>, ApiError>` -- the `#[from]` derives on `ApiError`
  automatically convert `ModelError`, `ProviderError`, `ScanError`,
  `ConfigError` without per-handler mapping code.
- **Compile-time exhaustiveness guard.** Adding a new error variant to
  any mapped type (`ModelError`, etc.) produces a compile-time
  exhaustiveness error in `ApiError::into_response`, catching missing
  mappings before runtime. Trust this -- do not add a wildcard arm.

See `.agents/context.md` for the full HTTP-status-to-error-code mapping
table. The table must be kept in sync with the enum match arms.

------------------------------------------------------------------------

## ADR-007: Licensing -- dual MIT / Apache-2.0
Standard Rust ecosystem convention. Keeps the project maximally reusable
and signals real open source, not source-available-with-strings.
`LICENSE-MIT` and `LICENSE-APACHE` both live at repo root.

------------------------------------------------------------------------

## ADR-008: Donations, not paywalls
No feature ever sits behind a paywall in the core project. A donations
link (GitHub Sponsors or Open Collective -- pick one before Phase 1 ships)
is the only monetization surface. This is a product-philosophy
constraint, not a style preference.

------------------------------------------------------------------------

## ADR-009: Benchmarking discipline
Every scanning / perf-sensitive task must be checked against the north
star numbers (sub-3s scan of 10k files, ~20MB idle RAM) before being
marked done. Record results in `docs/benchmarks.md`, not just in commit
messages.

------------------------------------------------------------------------

## ADR-010: Model provider
DeepSeek via an OpenAI-compatible endpoint. `deepseek-v4-flash` is the
default model for routine tasks; `deepseek-v4-pro` is reserved for
architecturally tricky work (streaming protocol design, the transcoding
pipeline, subtitle sync logic). The model choice is a local convention,
not a hard dependency -- swap the endpoint and model name in whatever
tool you use to interact with the project.

------------------------------------------------------------------------

## ADR-011: Human-in-the-loop
Don't ever do critical actions without getting an explicit confirmation.
Such actions include (and are not limited to):
- Manipulating data (database, caching server, etc.)
- Accessing prod (via SSH or such)
- Committing code to the repository

------------------------------------------------------------------------

## ADR-012: Documentation
Keep in-code comments short and to the point without losing context. It
is acceptable to write longer in-code comments if needed, but prefer
shorter versions of descriptions. Refrain from mentioning other brands
(tools and services) unless 100% necessary -- even then, mention them in
docs (`.md` files), not in-code comments, unless truly needed.

Inline (`//`) comments are reserved for non-obvious intent, constraints,
or tradeoffs; delete a comment that merely restates the code. Do not
reference task or decision identifiers (`MAR-XXX`, `ADR-XXX`, issue
numbers) in code comments -- those live in `.agents/decisions.md`,
`.agents/tasks/TASKS.md`, and `docs/`.

**Amendment (2026-08-16):** *citing* a task/decision identifier in a code
comment is permitted when it explains *why* code exists or where a
documented trade-off lives (e.g. "the composite browse index awaits the
ADR-009 benchmark pass"); the prohibition targets comments that *duplicate*
the documentation's content. A comment that only restates a rule already
written down elsewhere should reference it, not re-explain it.

Later on, all written comments will be used to generate our docs, so
we must ensure that upon completing any task, we do a quick check that
all documentation points are updated (rust files, and markdown files).

### Doc map -- where documentation lives (amended 2026-08-05)

`docs/README.md` is the **index** -- every doc is reachable from it, and
any task that adds or moves a doc must update it. The docs are organized by
reader role (run it / build a client / contribute), and **each doc has a
bounded job**:

| Doc | Job -- the only thing it may contain |
|---|---|
| `docs/architecture.md` | The system's **stable shape**: crate rules, ERD, data flows, config resolution, error mapping, repository pattern, deferred gaps. Structural truth only -- **no feature-recap sections** |
| `docs/api-getting-started.md` | Client-facing API guide (auth, pagination, walkthrough, versioning) |
| `docs/deployment.md` | Docker + single-binary deployment paths, the ffmpeg decision |
| `docs/remote-access.md` | TLS/proxy/tunnel setup and the `trusted_proxies` story |
| `docs/benchmarks.md` | Measured performance data (ADR-009) |
| `docs/metadata-provider.md` | Verified provider research -- limits, ship/defer status |
| `docs/features/<name>.md` | Feature deep-dives that need prose beyond the OpenAPI spec (created by the shipping task, linked from the index) |
| `docs/plans/` | Active plans only; plans of shipped tasks move to `docs/plans/archive/` |
| `.agents/context.md` | Living task history and current codebase state -- **not** a doc for readers |

### `docs/architecture.md` must stay in sync -- but only its own scope

`docs/architecture.md` reflects the **current** state of the system's stable
shape. Any task that changes one of these areas must update the
corresponding diagram or section -- **and nothing else there**:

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

### The no-bloat rule

- **Never append a feature-history section to `docs/architecture.md`.**
  A feature that needs prose beyond the OpenAPI spec gets
  `docs/features/<name>.md` (created by the task that ships it, linked from
  `docs/README.md`); `architecture.md` gets at most a schema entry and a
  one-line pointer.
- **API surface is documented by the code** (utoipa annotations →
  `/api/v1/openapi.json`) and the getting-started guide. Do not duplicate
  endpoint docs in markdown.
- **Task history is `.agents/context.md`'s job.** Markdown docs describe
  the system as it is, not the story of how it got there.
- **A doc that a reader can't reach from `docs/README.md` is a mistake.**
  Every new doc gets an index entry in the same task.

This is not optional -- an outdated diagram is worse than no diagram.
Treat it the same way you treat `mariner.toml.example`: if the real
system changed, the doc must change with it.

------------------------------------------------------------------------

## ADR-013: Testing is mandatory

Even when a task doesn't strictly mention testing, write solid test cases
for all happy flows and edge cases with proper titles -- unless there's a
strong reason tests aren't needed, in which case request permission to
drop them and only do so once approved.

### Test file layout (FRONTEND/REACT)

- Co-located tests live in `__tests__/` subdirectories next to the code
  they exercise (e.g. `src/hooks/__tests__/use-scan.test.ts`).
- Shared test infrastructure (factories, mocks, routing helpers) lives in
  `src/test/` — never duplicate `FakeEventSource`, entity factories, or
  client-mock shapes across test files.

### Test data factories (BACKEND/RUST)

- Every domain entity has a canonical `seed_*` factory in
  `crates/core/src/test_support.rs` (gated behind the `test-utils`
  feature). Tests construct entities through factories, not by spelling
  out `NewLibrary { ... }` / `NewMediaItem::builder()...` struct literals
  inline.
- When a `New*` struct gains a required field, only the factory function
  changes — no test call site needs updating.
- Factories provide sensible defaults for every non-essential field;
  tests that need a specific value pass it as a parameter.

------------------------------------------------------------------------

## ADR-014: Repository pattern on top of sqlx
No ORM (ADR-003 stands), but no raw `sqlx::query!`/`sqlx::query_as!`
calls scattered outside `crates/core/src/models/` either. Every table
gets exactly one module in `crates/core/src/models/` (e.g.
`models/library.rs`) that owns both the struct definition *and* every
typed async function that touches that table -- insert, find-by-x,
update, etc. -- each built on `sqlx::query_as!` for compile-time
verification. Callers (scanner, API handlers, admin tools, anything)
call these repository functions; they never write SQL directly, and
never reach into another table's module to hand-roll a query themselves.

This exists so that the business rules already embedded in a table's
queries -- e.g. the `ON DELETE RESTRICT` decision and the no-silent-
metadata-overwrite design from MAR-003 -- live in exactly one place and
are inherited automatically by every future caller, instead of being
re-implemented (and potentially re-broken) differently by each new
task that touches the table. Apply this from the very first model
module onward -- do not treat it as a refactor to do later.

**Write path (amended 2026-08-13):** the single-writer architecture
centralizes the *mechanical* write-SQL templates in
`crates/core/src/write_actor.rs`. The repository module still owns everything
business-relevant -- `TableName`, column lists, bound values, conflict
targets, idempotency rules, and error mapping -- and the service/handler
still calls the repository function. This deliberately relaxes the "no SQL
outside `models/`" wording above for the **write path only**; reads remain
unchanged on `SqlitePool`. See `docs/plans/archive/write-actor.md`.

------------------------------------------------------------------------

## ADR-015: Maintaining config integrity
When creating, updating, or removing any config, carefully check and
update every reference to that config across context.md, all crates,
and documentation -- in-code comments and documentation files alike.
This includes all code, test cases, config templates, etc.

Start by searching for existing use cases of current config keys, and then ensure
that the updates (addition, alteration, or deletion) reflects in all places.

------------------------------------------------------------------------

## ADR-016: Blocking work in async handlers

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

------------------------------------------------------------------------

## ADR-017: Response DTOs live in dedicated `dto` modules

Every API response type (`LibraryResponse`, `ItemResponse`,
`PaginatedItemsResponse`, etc.) is defined in a `dto.rs` module under
`crates/api/src/routes/` -- flat for now, per-group subdirectories as the
route surface grows. Handlers import DTOs from the `dto` module, never
from each other's handler modules.

This keeps wire-format types decoupled from handler logic and avoids
cross-module re-imports guarded by `#[allow(unused_imports)]` (which
silence real dead-import warnings and mask utoipa macro hygiene changes).

When a new endpoint returns a DTO that already exists, import it from
`dto` -- do not duplicate the struct or re-import through another handler
module.

------------------------------------------------------------------------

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

Crate A enables it in `[dev-dependencies]` only -- never in
`[dependencies]` -- so production builds never compile test code:

```toml
[dev-dependencies]
mariner-core = { path = "../core", features = ["test-utils"] }
```

This is the single sanctioned pattern for cross-crate test sharing in
this workspace. Do not invent a second mechanism (e.g. a separate
`test-utils` crate, `#[cfg(test)]` re-exports in `lib.rs`, or a build
script that copies helpers).

**Amendment (2026-08-17):** `mariner-bench` enables `test-utils` in its
`[dependencies]` (not `[dev-dependencies]`) — the bench binary is dev
infrastructure that seeds/queries repositories directly, and it must link
against them in release builds. Because feature unification applies across
the workspace, every workspace build then re-exports the repo layer as
`pub`; the production-mode `cargo check -p api` gate (ADR-032) is the
accepted mitigation and the API surface is verified against it on every
change. This is the single sanctioned exception.

------------------------------------------------------------------------

## ADR-019: Response DTOs have constructors, not manual struct literals in handlers

Every API response DTO in `crates/api/src/routes/dto.rs` that is built
from domain types must expose a named constructor (e.g. `from_item`,
`from_library`) that takes references to the domain types and produces
the DTO. Handlers call these constructors -- they never hand-roll the
struct literal field by field.

This prevents three problems:

1. **Duplicate mapping** -- the same DTO built in two endpoints diverges
   because one handler maps a field differently than the other.
2. **Schema drift** -- adding a field to a DTO silently misses one of the
   three call sites that build it manually.
3. **Handler bloat** -- a 20-line struct literal buried inside a handler
   obscures the actual request/response flow.

### Constructor shape

- Lives on the DTO struct in `dto.rs` -- never in a handler module.
- Takes domain types by reference (no ownership transfer unless
  necessary).
- Accepts any cross-cutting data that isn't strictly a domain field
  (e.g. `item_count` for `LibraryResponse`) as a separate parameter.
- Is a plain synchronous function -- no async, no DB access. If the
  constructor genuinely needs an async call, that logic stays in the
  handler (or a route-module helper like `item_with_metadata`) and the
  constructor is called with the already-resolved data.

New DTOs added in future tasks must follow this pattern from their first
commit -- do not treat it as a refactor to do later.

------------------------------------------------------------------------

## ADR-020: Prefer cohesive parameter objects over long parameter lists

Function signatures should communicate intent.

When multiple parameters naturally belong to a single concept, represent that concept as its own type instead of passing a growing list of primitives.

Prefer:

```rust
service.create_library(CreateLibraryRequest {
    name,
    path,
    provider,
});
```

over:

```rust
service.create_library(name, path, provider);
```

when those values collectively represent one business concept.

### Guidelines

- Zero to three parameters is generally acceptable when each parameter has a distinct responsibility.
- If a function grows beyond three parameters, evaluate whether a cohesive domain type or options struct better represents the inputs.
- Do not introduce "parameter bag" structs solely to reduce parameter count. Every new type should model a meaningful concept in the domain.
- Prefer domain-specific types (`LibraryId`, `LibraryPath`, `ScanOptions`) over generic primitives (`String`, `PathBuf`, `bool`) whenever practical.

The goal is not to minimize parameter count--it is to maximize readability, type safety, and maintainability.

------------------------------------------------------------------------

## ADR-021: Dependency direction

Dependencies always point inward.

The workspace follows a strict dependency hierarchy:

```text
┌─────────────┐
│     API     │
└──────┬──────┘
       │
┌──────▼──────┐
│ Application │
│  Services   │
└──────┬──────┘
       │
┌──────▼──────┐
│   Domain    │
│    Core     │
└──────┬──────┘
       │
┌──────▼──────┐
│Repositories │
│ / Providers │
└─────────────┘
```

Rules:

- Outer layers may depend on inner layers.
- Inner layers must never depend on outer layers.
- `core` must not depend on HTTP, Axum, DTOs, or transport-specific types.
- API response/request DTOs never appear in `core`.
- Business logic must remain reusable outside HTTP (CLI, tests, future gRPC, etc.).

Any exception requires a dedicated ADR.

------------------------------------------------------------------------

## ADR-022: Business logic belongs in services

HTTP handlers coordinate requests; they do not implement business logic.

Responsibilities are split as follows:

- **Handlers**
  - Validate and deserialize requests.
  - Invoke exactly one application service where practical.
  - Convert service results into DTOs.
  - Never coordinate multiple repositories.

- **Application Services**
  - Implement use cases.
  - Coordinate repositories and providers.
  - Enforce business rules.
  - Own transactions.

- **Repositories**
  - Persist and retrieve data.
  - Never contain business decisions.

- **WriteActor (single-writer exception)**
  - Owns the *mechanical* write-side rules for multi-table atomic commands
    (`EnrichItem`, `ProbeItem`, `ScaffoldTvHierarchy`): name normalization,
    dedup, and find-or-insert of linkage rows (shows/seasons/artists/albums/
    genres/people). These rules live in the actor — not a service — because
    they must run inside the single write transaction to stay atomic. The
    higher-level business decisions (what metadata to write, `needs_review`,
    provider selection, rate limiting) stay in the enrichment/probe services,
    which build the typed `WriteCommand` payload.

If a handler begins orchestrating multiple repositories or providers, that logic belongs in a service.

------------------------------------------------------------------------

## ADR-023: Module encapsulation

Every module exposes a minimal public API.

A module should have one obvious entry point, while implementation details remain private.

Example:

```text
scanner/
├── mod.rs
├── service.rs
├── hashing.rs
├── metadata.rs
└── walker.rs
```

External modules import only:

```rust
scanner::ScannerService
```

Implementation modules should not become part of the project's public API.

This reduces coupling and makes future refactoring significantly easier.

------------------------------------------------------------------------

## ADR-024: Domain-specific types over primitives

Avoid primitive obsession.

Whenever a primitive has domain meaning, represent it with its own type.

Prefer:

```rust
LibraryId
ItemId
LibraryPath
ProviderId
```

instead of:

```rust
String
Uuid
PathBuf
```

when the semantic meaning matters.

This allows the compiler to prevent entire classes of bugs by making invalid states unrepresentable.

------------------------------------------------------------------------

## ADR-025: Domain events for side effects

Business actions should emit domain events instead of directly coordinating unrelated concerns.

Example:

```text
Library scanned
        │
        ▼
LibraryScanned event
        │
        ├── Update search index
        ├── Refresh cache
        ├── Notify websocket clients
        ├── Publish metrics
        └── Write audit log
```

This keeps use cases focused while allowing new behaviors to be added without modifying existing business logic.

Events should describe facts that already happened, not commands.

------------------------------------------------------------------------

## ADR-026: Constructors represent invariants

Constructors exist to guarantee valid domain objects.

When creating complex objects:

- Simple types may expose `new()`.
- Types with many optional fields should expose a builder.
- Invalid objects must not be constructible.

Never expose public mutable fields simply to make construction easier.

The compiler should enforce domain invariants wherever practical.

------------------------------------------------------------------------

## ADR-027: Services own one business capability

Each service should represent one business capability.

Examples:

- `ScannerService`
- `LibraryService`
- `MetadataService`

Avoid "mega services" that gradually absorb unrelated responsibilities.

If a service begins handling multiple independent capabilities, split it into smaller services before complexity accumulates.

Service boundaries should reflect business concepts rather than implementation details.

------------------------------------------------------------------------

## ADR-028: API documentation integrity

The OpenAPI spec at `/api/v1/openapi.json` and the getting-started guide
at `docs/api-getting-started.md` are the **public contract** for
third-party clients. They must never drift from the real router.

### When you add or change a route handler

1. **`#[utoipa::path]` annotation** -- Every handler exposed via a router
   MUST carry a non-stub `#[utoipa::path]` attribute with real status
   codes, response body schemas, and path/query parameters.
2. **`ApiDoc` registration** -- The new handler MUST appear in the
   `paths(...)` list of `ApiDoc` in `crates/api/src/lib.rs`. Any new
   request/response schema MUST appear in `components(schemas(...))`.
   New tag groups MUST appear in `tags(...)` in **user-journey order**
   (system → auth → sessions → settings → users → libraries → items →
   search → genres → people → shows → music → streaming → subtitles →
   playback → favorites → collections → smart-playlists → metadata →
   enrichment → share-tokens → share → downloads -- this order is the
   reading order in the Scalar UI sidebar; `sessions`/`settings` sit with
   auth where the journey reaches them, `downloads` follows share as the
   last user-facing media feature, and the ops tags -- events, webhooks,
   admin, backups -- form a deliberate tail after it, never interleaved
   into the media journey).
3. **Sub-router convention** -- Every route module exposes `pub fn
   router() -> Router<AppState>` registering its full paths. `routes/mod.rs`
   composes via `Router::merge`. The `#[utoipa::path]` path string and
   the router registration MUST match exactly -- drift is a bug.

### When you change the client-facing API surface

- **`docs/api-getting-started.md`** -- If the change affects the worked
  example (list → browse → stream), the session/auth lifecycle, the
  pagination contract, or the versioning stance, update the guide.

### When you change DTOs, error responses, or status codes

- **`.agents/context.md` Router table** -- Every endpoint must appear
  in the router table with its prefix, route, method, handler, and
  OpenAPI tag.
- **`.agents/context.md` DTO list** -- Every response DTO must be listed.
- **`.agents/context.md` Error-to-HTTP mapping** -- Every new error variant
  must be documented in the mapping table.

### Tags order is intentional

The tags list in `ApiDoc` determines the order of groups in the Scalar
UI sidebar. Do not reorder casually -- the current order follows a
logical user journey. If a new tag is needed, place it where it fits in
that journey, not at the end (the one exception: ops tags -- events,
webhooks, admin, backups -- deliberately tail the media journey; see the
registration checklist above).

------------------------------------------------------------------------

## ADR-029: Release & packaging -- two deliberate distribution paths

Mariner ships through **two distribution paths, deliberately split by who
supplies the external binaries** (ffmpeg/ffprobe):

| Path | ffmpeg/ffprobe | Since |
|---|---|---|
| Docker image (`Dockerfile`, `docs/deployment.md`) | **Bundled** -- Debian's `ffmpeg` package | MAR-039 |
| Single binary (`scripts/release.sh`, `docs/deployment.md`) | **Required separate install** -- never vendored | MAR-040 |

### Decisions

1. **ffmpeg/ffprobe are never vendored into the single-binary artifact.**
   A GPL ffmpeg build would make the bundle-as-a-whole GPL, incompatible
   with the MIT/Apache-2.0 dual license (ADR-007); a custom LGPL-only
   ffmpeg build is a permanent maintenance cost. The Docker image is the
   only "batteries included" path. This is a deliberate split, not an
   oversight.
2. **Missing ffmpeg/ffprobe is a startup failure, not a runtime mystery.**
   The binary checks PATH before serving (`mariner_core::external`,
   MAR-040) and exits with a plain-language banner. No panics, no cryptic
   subprocess errors.
3. **musl static linking where the target supports it** -- the Rust side
   (SQLite included) is a true zero-dependency static binary on
   `*-linux-musl` targets; that never covers ffmpeg (decision 1).
4. **Every release is produced only by `scripts/release.sh`** -- versioned
   artifacts (`mariner-v<V>-<T>.tar.gz`), licenses in every tarball,
   SHA-256 checksums (`SHA256SUMS.txt` + per-artifact `.sha256`), release
   notes from git history, and host smoke tests that actually run the
   binary (serve `/api/v1/health` + scan). Artifacts are gitignored
   (`dist/`) and excluded from the Docker build context (`.dockerignore`).
5. **Artifact signing**: SHA-256 checksums now; GPG signing only after a
   release-key decision exists. No keys exist yet.

### Implications for future tasks

- A feature that shells out to an external binary (ffmpeg, ffprobe, or
  anything new) MUST treat it as required-but-unbundled: resolved from
  `PATH` at runtime, a clean error path when missing, documented as a
  separate install in `docs/deployment.md`,
  and present in the Docker image.
- New *mandatory* external tools must be added to
  `mariner_core::external::REQUIRED_EXTERNAL_TOOLS` so the startup check
  covers them.
- Any deployment-affecting change (ports, proxies, volumes, config
  surface) must land in BOTH deployment docs -- a fix in one path alone is
  incomplete.
- Standing non-goals unless a future ADR overrides them: no vendored
  ffmpeg, no auto-update mechanism, no apt/homebrew/package-manager
  distribution.

------------------------------------------------------------------------

## ADR-030: UUID identifiers everywhere

All entity ids are **UUID v7 strings** (`TEXT PRIMARY KEY`, RFC 9562),
generated application-side and bound into every INSERT — SQLite never
mints ids. Security-sensitive tokens (sessions, share tokens, HLS
session keys) use **UUID v4** for maximum randomness — they are never
range-scanned and don't benefit from time-ordering.
`INTEGER PRIMARY KEY AUTOINCREMENT` is gone from the schema.

### Rationale

1. **No race conditions on id generation.** AUTOINCREMENT relies on the
   database connection to mint ids; concurrent writers and cache/db
   splits can collide or corrupt relationships (the downloads table's
   old `MAX(id)+1` trick was a textbook example). UUIDs are minted
   client-side, collision-free across processes and restarts.
2. **Unguessable, non-enumerable ids.** Sequential ids leak library size
   and enable id-walking attacks on unauthenticated or token-scoped
   endpoints (guest shares, downloads).
3. **Pre-alpha timing.** No deployed databases existed, so migrations
   were rewritten in place (no data-migration burden). This window closes
   once a release ships.
4. **B-tree write locality (v7 over v4).** UUID v7 is time-ordered
   (millisecond timestamp + monotonic counter). In SQLite TEXT PKs, v7
   appends near the B-tree tail during bulk scanner inserts — reducing
   page splits and write amplification vs. randomly-distributed v4 PKs.
   `ORDER BY id` also becomes creation order for free, so "recently
   added" browsing needs no extra sort column. The v7-created timestamp
   is not considered sensitive for a personal media server.
5. **Security tokens stay v4.** Session tokens, share tokens, and HLS
   session keys are pure-random UUID v4 (`uuid::Uuid::new_v4()`). They
   are never used as table primary keys in range scans (lookups are
   always exact-match by token string), so v7's time-ordering gives no
   benefit. v4's full 122-bit randomness is the right choice for
   unguessable bearer credentials.

### Decisions

1. **30 id newtypes** (see `domain.rs`), each wrapping `String`,
   generated via `XxxId::new()` (`uuid::Uuid::now_v7`). `parse_str()`
   validates **and canonicalizes to hyphenated lowercase** UUID format
   (`ModelError::InvalidId`, 422 at the API) — input like
   `urn:uuid:...`, `{braced}`, or simple (no-hyphen) forms is accepted
   by the uuid crate's parser but is normalized before storage so
   equality comparisons and foreign-key lookups always match.
2. **Every repo INSERT binds `XxxId::new()` as `?1`** with `id` in the
   column list; `RETURNING id` returns the bound value. The only tables
   without an id column are share_tokens (token PK) and user_libraries
   (composite PK). `sessions` gained an opaque UUID v7 `id` PK so the
   admin device list revokes by id — the bearer token is a UNIQUE v4
   column, never serialized to clients (migration
   `20260815000005_session_ids.sql`).
3. **API surface**: ids serialize as strings. Handlers use
   `Path(id): Path<String>` + `XxxId::parse_str(&id)?` (validates +
   canonicalizes — malformed ids get 422, not a misleading 404). DTO
   id fields are `String`.
4. **Id newtypes are opaque** (ADR-026): the inner `String` is private;
   construction is only via `XxxId::new()` or validated `parse_str()`/
   `FromStr`.
5. **Newtypes are non-Copy** (they wrap `String`) — reuse sites use
   `.clone()` or references.
6. **Ordering**: `ORDER BY <id>` is time-ordered (v7 timestamp +
   counter). Same-second ties on `created_at DESC, id DESC` (favorites,
   smart playlists) now list newest-inserted-first within a same-second
   bucket. Tests still pin timestamp ordering only. `users` lists order
   by `username` instead of id.
7. **Cache layout**: trickplay sprite dirs, subtitle cache dirs, and
   download cache files are keyed by the UUID string (paths are stored
   in the DB, so serving/cleanup are unaffected).
8. **v7 vs v4 split**: every **entity id** (30 newtypes in `domain.rs`)
   uses v7 via `XxxId::new()` → `Uuid::now_v7()`. Security **tokens**
   (session tokens, share tokens, HLS keys) use v4 via bare
   `Uuid::new_v4().to_string()` — they are never foreign-keyed by an
   entity and benefit from maximum randomness. Session tokens sit under
   an opaque UUID v7 `id` PK (revoke-by-id, §2); share tokens remain
   the token-as-PK case.

### Implications for future tasks

- New tables MUST use `TEXT PRIMARY KEY` + app-generated UUID v7; never
  add an AUTOINCREMENT id.
- Security-sensitive tokens (sessions, share tokens, HLS keys, future
  bearer credentials) MUST use UUID v4 for maximum randomness.
- New id fields MUST be newtypes from `domain.rs` (ADR-024) — never bare
  `String` or `i64`.
- Do not reintroduce numeric ordering assumptions on ids in tests or
  queries; order by a real timestamp/name column when ordering matters.
  `ORDER BY id` is creation order (v7 time-ordering) and may be relied
  on where that semantic is appropriate.

------------------------------------------------------------------------

## ADR-031: Web UI --- React SPA with generated API types

The web UI is a React SPA under `web/`, built with Vite and served by
the Mariner binary in production.

### Decisions

-   React + React DOM + Vite.
-   Strict TypeScript.
-   ESLint and Vitest are mandatory quality gates.
-   The backend OpenAPI specification is the source of truth for API
    types.
-   `openapi-typescript` generates `web/src/types/api.ts`.
-   Generated files are never hand-edited.
-   Authentication uses the existing httpOnly session cookie.
    Client-side auth tokens are prohibited.
-   Real-time updates use the existing SSE endpoint.
-   TanStack Query owns server-state caching and synchronization.
-   TanStack Router owns application routing and URL search state.
-   Tailwind is the styling system and the existing design-system
    primitives are preferred over introducing another UI system.

### API generation

A backend change affecting the API contract must regenerate:

``` text
openapi/spec.json
web/src/types/api.ts
```

before the change is considered complete.

------------------------------------------------------------------------

## ADR-032: Monorepo verification is change-scoped

Verification should be proportional to the changed surface.

### Rules

-   Rust-only changes run the Rust gates.
-   Web-only changes run the web gates.
-   API/OpenAPI changes run the relevant Rust gates and the frontend
    type/lint gates.
-   `scripts/verify.sh --all` remains available for release validation
    or broad changes.
-   CI may run the full gate regardless of local scope.
-   A task's declared scope should guide which checks are expected
    before completion.

Change scoping must never be used to skip a gate that is relevant to the
changed behavior.

------------------------------------------------------------------------

# React Architecture

## ADR-033: Components have clear responsibilities

Components should be cohesive and primarily concerned with rendering and
user interaction.

### Rules

-   A component should have one clear responsibility.
-   Avoid components that simultaneously contain unrelated data
    fetching, business rules, state management, and large amounts of UI.
-   Complex business logic should be extracted into functions or
    application services.
-   Repeated UI should be extracted when the abstraction is genuinely
    understood.
-   Do not split components merely to satisfy an arbitrary line-count
    threshold.

The objective is cohesion and readability, not a large number of tiny
components.

------------------------------------------------------------------------

## ADR-034: Pages coordinate; components present

Pages are responsible for composing a feature and connecting it to
application state.

Presentational components should receive the data they need through
props.

Preferred:

``` tsx
function LibraryPage() {
    const library = useLibrary();

    return <LibraryView library={library} />;
}
```

### Rules

-   Pages may call feature hooks.
-   Reusable presentational components should not fetch arbitrary
    application data themselves.
-   Components should not contain transport-specific API calls.
-   Business rules should not be hidden inside JSX.
-   Extract logic when doing so makes ownership or testing clearer.

This is a guideline, not a ban on all data-aware components. A component
may own data access when that data is intrinsically part of that
component's responsibility.

------------------------------------------------------------------------

## ADR-035: Composition over configuration

Prefer composable component APIs over large collections of boolean flags
and mutually interacting props.

Avoid APIs where many booleans create an implicit state machine.

Prefer meaningful variants and composition:

``` tsx
<Dialog>
    <Dialog.Header />
    <Dialog.Body />
    <Dialog.Footer />
</Dialog>
```

### Rules

-   Boolean props are acceptable for simple, independent behavior.
-   Do not use combinations of booleans to represent complex visual
    variants.
-   Use discriminated unions when props represent mutually exclusive
    states.
-   Prefer composition when callers need materially different
    structures.

------------------------------------------------------------------------

## ADR-036: Props are intentional APIs

A component's props are its public contract.

### Rules

-   Pass the smallest meaningful data surface a component needs.
-   Prefer domain-specific prop names over generic `data`, `config`, or
    `value` when intent matters.
-   Avoid passing entire domain objects when only a small subset is
    required.
-   Avoid optional-prop combinations that permit invalid states.
-   Use explicit types for mutually exclusive states.
-   Do not expose implementation details merely for convenience.

------------------------------------------------------------------------

## ADR-037: Hooks encapsulate reusable React behavior

Custom hooks are the default mechanism for reusable React-specific
behavior.

### Rules

-   Hooks may own data access, subscriptions, reusable interaction
    behavior, and derived UI state.
-   Hooks should expose a small, intentional API.
-   Hooks must not contain presentation.
-   Domain logic that does not require React belongs in ordinary
    functions or services.
-   Do not create a hook merely to move arbitrary code out of a
    component.

A hook should represent a meaningful capability, not simply be a wrapper
around one line of code.

------------------------------------------------------------------------

## ADR-038: Server state and client state are different

Server state is data whose authoritative source is external to the UI.
Client state is owned by the application.

### Server state

Examples:

-   Libraries
-   Media
-   Users
-   Metadata
-   API responses

### Client state

Examples:

-   Modal visibility
-   Selected tab
-   Form drafts
-   Temporary UI state
-   Local preferences

### Rules

-   TanStack Query owns server-state caching, synchronization, and
    request lifecycle.
-   Do not copy server state into React state unless the copy
    intentionally represents a different concept, such as an editable
    draft.
-   Do not use a global client store as a second server cache.
-   Keep ephemeral UI state local whenever practical.

------------------------------------------------------------------------

## ADR-039: State lives at the narrowest useful scope

State should have one obvious owner.

Use this preference order:

1.  Derived value
2.  Local component state
3.  Feature-level state
4.  Context for genuinely cross-cutting state
5.  Global state only when explicitly justified

### Rules

-   Do not introduce global state for convenience.
-   Do not store values that can be derived.
-   Do not duplicate the same state in multiple stores.
-   Context is not a replacement for server-state management.
-   A new global state library requires a separate architectural
    decision.

------------------------------------------------------------------------

## ADR-040: URL state belongs in the router

State that should survive navigation, be shareable, or be represented by
a URL belongs in routing/search parameters.

Examples:

-   Pagination
-   Filters
-   Search queries
-   Selected season
-   Sort order

Do not mirror URL state into `useState` without a concrete reason.

------------------------------------------------------------------------

## ADR-041: Derived state is calculated, not synchronized

If a value can be deterministically derived from props or existing
state, calculate it.

Prefer:

``` tsx
const visibleItems = items.filter(isVisible);
```

over storing `visibleItems` separately and synchronizing it with an
effect.

### Rules

-   Avoid redundant sources of truth.
-   Do not use effects to synchronize values that can be calculated
    during render.
-   Use memoization only when it provides a real benefit.

------------------------------------------------------------------------

## ADR-042: useEffect is for external synchronization

`useEffect` should primarily synchronize React with systems outside
React.

Good uses include:

-   Browser APIs
-   Subscriptions
-   Timers
-   Imperative third-party libraries
-   External resources whose lifecycle follows the component

Do not use an effect merely to:

-   Derive state.
-   Respond to a user event.
-   Synchronize two pieces of React state.
-   Trigger work that belongs naturally in an event handler.

Every effect should have a clear reason why the work cannot simply
happen during rendering or in response to the event that caused it.

------------------------------------------------------------------------

## ADR-043: User intent is handled by events

User actions belong in event handlers.

Examples:

-   Clicks
-   Form submission
-   Keyboard actions
-   Drag/drop
-   Explicit user commands

Prefer:

``` tsx
onClick={handleDelete}
```

over setting an intermediate flag and waiting for an effect to observe
it.

Event handlers may invoke mutations and application services, but
complex behavior should be delegated rather than embedded in JSX.

------------------------------------------------------------------------

## ADR-044: API access has an explicit boundary

Components must not contain raw API transport logic.

### Rules

-   Do not call raw `fetch()` against application endpoints from
    components.
-   Do not hand-write API response interfaces when generated API types
    exist.
-   HTTP-specific configuration belongs in the API/client layer.
-   Feature hooks consume the structured client.
-   API DTOs should not leak transport concerns unnecessarily into
    presentation code.

The current structured client (`lib/client.ts`) is the preferred
application API surface.

------------------------------------------------------------------------

## ADR-045: Generated API types are the source of truth

Backend API contracts are generated from the OpenAPI specification.

### Rules

-   Never hand-edit `web/src/types/api.ts`.
-   Never create duplicate interfaces for API responses that already
    have generated types.
-   When the API contract changes, regenerate the OpenAPI artifacts
    before finishing the task.
-   Mapping API DTOs into a frontend model is allowed when the frontend
    has a genuinely different domain concept.

Generated types eliminate contract drift; they do not eliminate the need
for deliberate domain modeling.

------------------------------------------------------------------------

## ADR-046: Query keys and server-state behavior are centralized

TanStack Query usage follows consistent domain boundaries.

### Rules

-   Query keys are defined through shared helpers in
    `lib/query-keys.ts`.
-   Data access is exposed through domain-oriented hooks.
-   Mutations invalidate the exact queries whose data may have changed.
-   The SSE event stream has one dedicated integration point rather than
    scattered `EventSource` instances.
-   Do not create a second cache for the same server data.

Optimize cache behavior only when there is a demonstrated need.

------------------------------------------------------------------------

## ADR-047: Async UI states are explicit

Asynchronous features must intentionally handle the states relevant to
their behavior.

At minimum, consider:

``` text
loading
success
empty
error
```

Where relevant, also model:

``` text
saving
deleting
refreshing
permission denied
offline
```

Do not let `undefined` or incidental rendering behavior become the
application's implicit state machine.

Shared primitives such as `Skeleton`, `EmptyState`, `ErrorState`, and
`RouteFallback` should be reused where they fit.

------------------------------------------------------------------------

## ADR-048: Forms have explicit ownership and validation

Forms should have a clear owner for their state and validation.

### Rules

-   Client validation exists for user experience; it never replaces
    server validation.
-   Submission state must prevent accidental duplicate operations where
    necessary.
-   Server validation errors must be representable in the UI.
-   Form controls must use semantic labels and accessible error
    relationships.
-   Do not scatter one form's state across unrelated global stores.

Use a form library only when the form complexity justifies it; simple
forms should remain simple.

------------------------------------------------------------------------

## ADR-049: Accessibility is part of completion

Accessibility is a functional requirement.

### Rules

-   Prefer semantic HTML.
-   Interactive controls must be keyboard accessible.
-   Form controls require accessible labels.
-   Icon-only controls require accessible names.
-   Dialogs and dynamic UI must manage focus appropriately.
-   Do not use color as the only mechanism for communicating meaning.
-   Respect reduced-motion preferences.
-   Use the existing design-system primitives when they already provide
    accessible behavior.

Every new screen should receive a basic keyboard and focus review before
completion.

------------------------------------------------------------------------

## ADR-050: Styling follows the design system

The design system is the source of truth for visual tokens.

### Rules

-   New design tokens must be added to the design system and CSS token
    layer together.
-   Components should not depend on feature-specific styling conventions
    that duplicate the design system.

Sanctioned carve-out — dynamic values no static utility can express:

-   Named rules/`@utility`s in `web/src/index.css` (`transition-fade-hide`,
    `transition-height`, `transition-width`, `transition-right`,
    `.w-fill`/`.l-fill`/`.l-fill-left`/`.w-fill-width` driven by `--fill`
    custom properties, `.trickplay-preview` driven by `--preview-*`/`--sprite-*`
    custom properties, `subtitle-anchor-high/low`, `z-overlay`, `max-w-subtitle`,
    `w-mini-player`, `max-w-mini-player`, `volume-slider`). Components set
    only CSS custom properties via `cssVars` (`lib/utils.ts`) — never inline
    layout properties and never arbitrary-value utilities.
-   Every such addition MUST also update `designs/design-system.md` in the
    same change — a code-only carve-out is a silent workaround.

> Amended 2026-08-20: `.volume-slider` was dropped from this list when the
> volume control went horizontal; restored the same day for the vertical
> layout (`writing-mode: vertical-lr` + `direction: rtl`, min at the bottom,
> dragging up is louder).

Styling rules should protect consistency without preventing legitimate
one-off design work.

------------------------------------------------------------------------

## ADR-051: User-facing strings have a single boundary

User-facing copy should be easy to locate and replace when
internationalization is introduced.

### Rules

-   User-facing strings belong in the existing strings module rather
    than being scattered through JSX.
-   Do not concatenate user-facing sentences manually when interpolation
    can preserve translation flexibility.
-   Use `Intl` for dates, numbers, and relative-time formatting.
-   Do not introduce an i18n framework until there is a concrete need
    for one.

This rule prepares the codebase for i18n without prematurely introducing
an i18n architecture.

------------------------------------------------------------------------

## ADR-052: Performance is evidence-driven

Prefer simple React code until there is evidence that optimization is
needed.

### Rules

-   Do not add `useMemo` or `useCallback` reflexively.
-   Do not introduce global state to solve speculative rendering
    problems.
-   Measure expensive rendering or computation before optimizing it.
-   Use code splitting for genuinely heavy application areas.
-   Large collections should use an appropriate rendering strategy when
    their size warrants it.

Performance work should improve a measured bottleneck, not satisfy a
theoretical checklist.

------------------------------------------------------------------------

## ADR-053: Stable identity for list keys

React list keys must represent stable identity.

Prefer:

``` tsx
items.map(item => <Item key={item.id} />)
```

Avoid array indexes as keys when items can be inserted, removed,
reordered, or otherwise change identity.

------------------------------------------------------------------------

## ADR-054: Async operations must be lifecycle-safe

Asynchronous operations must account for stale or obsolete work.

### Rules

-   Prevent stale responses from overwriting newer state.
-   Cancel or ignore obsolete requests where appropriate.
-   Define concurrency behavior for mutations that can overlap.
-   Prefer the existing data-fetching abstractions when they already
    provide request lifecycle handling.

Do not build custom async lifecycle infrastructure without a concrete
problem to solve.

------------------------------------------------------------------------

# Testing & Production Quality

## ADR-055: Test behavior, not implementation

Tests should provide confidence in observable behavior and important
contracts.

### Rules

-   Prefer React Testing Library and user-facing behavior assertions.
-   Avoid testing React internals.
-   Avoid tests that merely assert implementation details such as
    specific state setter calls.
-   Unit test pure business logic directly.
-   Integration-test meaningful feature boundaries.
-   End-to-end test critical user journeys when appropriate.

Coverage percentage is not itself a quality target.

------------------------------------------------------------------------

## ADR-056: Business logic is testable without React

Logic that does not fundamentally require React should be implemented
independently of React.

This makes it:

-   Easier to test.
-   Easier to reuse.
-   Easier to reason about.
-   Less coupled to rendering.

Do not create hooks solely to make ordinary business logic callable from
components.

------------------------------------------------------------------------

## ADR-057: Runtime validation at trust boundaries

TypeScript types do not validate runtime data.

Data crossing an untrusted or external boundary must be validated when
correctness or security depends on its shape.

Relevant boundaries include:

-   API responses.
-   URL parameters.
-   Local storage.
-   User input.
-   External integrations.
-   Configuration.

Do not use type assertions as a substitute for runtime validation at
important trust boundaries.

------------------------------------------------------------------------

## ADR-058: Side effects have explicit ownership

Every side effect should have an obvious owner.

Examples:

``` text
API mutation       → data/application layer
localStorage       → persistence abstraction
WebSocket/SSE      → subscription layer
analytics          → analytics boundary
navigation         → routing/application layer
DOM manipulation   → component/effect boundary
```

Avoid scattering unrelated imperative behavior through components.

------------------------------------------------------------------------

## ADR-059: Shared abstractions must earn their existence

Do not abstract code merely because it appears twice.

Prefer duplication over an abstraction whose API is not yet understood.

A component, hook, or utility should become shared when:

-   Multiple consumers genuinely need it.
-   The common behavior is understood.
-   The abstraction has a meaningful name and contract.

The existing design-system primitives are intentionally exempt because
they are already established shared infrastructure.

------------------------------------------------------------------------

## ADR-060: Design-system primitives stay domain-agnostic

Shared UI primitives must not depend on business features.

Examples:

``` text
Button
Dialog
Input
Select
Tooltip
Table
Popover
```

may depend on shared UI infrastructure, but must not know about concepts
such as:

``` text
Library
Movie
Scan
User
Subscription
```

Feature components compose design-system primitives; the dependency does
not run in the opposite direction.

------------------------------------------------------------------------

## ADR-061: Security is enforced server-side

The frontend is not a security boundary.

### Rules

-   Never treat frontend validation as authorization.
-   Never place secrets in frontend-accessible code.
-   Never trust client-provided permissions.
-   Safely render untrusted content.
-   Avoid dangerous HTML injection APIs unless explicitly justified.
-   Authentication and authorization remain backend responsibilities.

Frontend checks exist to provide good UX and reduce accidental misuse,
not to enforce trust.

------------------------------------------------------------------------

## ADR-062: Dependencies require justification

Prefer the existing stack over adding another dependency.

Before adding a dependency, ask:

-   Does the existing stack already solve this?
-   Does the dependency materially reduce complexity?
-   Is it maintained?
-   Does it introduce meaningful bundle or runtime cost?
-   Does it create architectural coupling?

Do not add a library for trivial functionality that can be implemented
clearly with the existing stack.

------------------------------------------------------------------------

## ADR-063: Production readiness is behavior-based

A feature is production-ready when its relevant behavior and risks have
been addressed, not when a generic checklist has been mechanically
satisfied.

Depending on the feature, completion may include:

-   Type checking.
-   Linting.
-   Tests.
-   Accessibility review.
-   Loading/empty/error states.
-   Security review.
-   Performance review.
-   Observability.
-   Successful CI verification.

Only checks relevant to the feature need to be performed.

------------------------------------------------------------------------

## ADR-064: Keep React boring

The frontend should favor explicit, understandable React over clever
abstractions.

Avoid:

-   Application-specific mini-frameworks.
-   Deep hook chains with unclear ownership.
-   Generic abstractions without real consumers.
-   State machines where ordinary state is sufficient.
-   Memoization without evidence.
-   Architecture introduced solely for theoretical future requirements.

When two approaches provide comparable correctness and maintainability,
choose the simpler one.

The ADRs are guardrails, not a substitute for engineering judgment.

------------------------------------------------------------------------

## ADR-065: Large features live in feature folders

A feature that grows beyond a handful of files (components + hooks +
domain logic) lives under `web/src/features/<name>/` instead of
scattering across the global `src/hooks/` and `src/lib/` directories.

### Rules

-   The folder mirrors the feature's shape:
    `features/player/components/`, `features/player/hooks/`,
    `features/player/lib/`, `features/player/__tests__/`.
-   Entry points — the provider and the route page — sit at the folder
    root.
-   The global `src/hooks/` and `src/lib/` hold only code shared by more
    than one feature, or genuinely reusable utilities.
-   File-naming rules from ADR-031 apply unchanged inside the folder.

### Rationale

The player grew to ~35 implementation files held together by
`use-player-*` / `player-*` prefixes — a naming convention standing in
for a missing module boundary (ADR-059: a feature is not shared
infrastructure). A feature folder colocates the implementation, makes
the feature's footprint visible at a glance, and keeps the global
directories unambiguous (React colocation guidance).

## ADR-066: `LibraryItem` — browse surfaces return structured, tagged entries

The API's browse/listing endpoints return a discriminated `LibraryItem`
DTO instead of flat `ItemResponse` arrays mixed across media kinds. A
library browse is a list of `kind`-tagged entries — `movie`, `music`, or
`tv` — where a TV entry carries its full show → seasons → episodes
subtree. The presentation layer never receives a flat pile in which a
show's episodes are interspersed with movies/tracks.

### Decisions

-   New response DTOs (`crates/api/src/routes/dto.rs`): `LibraryItemResponse`
    (`#[serde(tag = "kind")]`: `Movie { item }` / `Music { item }` /
    `Tv { show, seasons }`), `TvSeasonEntryResponse { season, episodes }`,
    and `PaginatedLibraryItemsResponse { items, total, offset, limit }`.
-   Every browse/listing endpoint returns this shape uniformly:
    `/libraries/{id}/items`, `/libraries/{id}/movies`, `/genres/{id}/items`,
    `/people/{id}/credits`, `/search`, `/collections/{id}/items`,
    `/smart-playlists/{id}/items`, and guest-share library items. `/libraries/{id}/items`
    is **type-aware by library type** (TV → `kind:"tv"`; movie/music → items).
-   `ItemResponse` stays for **file-tight** surfaces where a flat list is
    unambiguous: item detail, season episode grids, `favorites` (a favorite is
    one playable file; resume is per file), and continue-watching.
-   `ShowResponse` no longer carries `episode_count`. The count is derived on
    the client from `seasons[].episodes.length` — a single source of truth
    (no duplicated counter to drift).
-   The merged-table union machinery (`SearchMatch` + `hydrate_matches` and the
    item+show flattening) is gone. The internal union query remains only as a
    **pagination/ordering id source**; matched shows are hydrated into
    `LibraryItem::Tv` with their full seasons/episodes via `hydrate_shows`
    (batch fetch, no N+1). Show-membership EXISTS queries (`count_*_shows`)
    are legitimate genre/person → episode membership semantics, not flattening.

### Rules for new UI code

-   Render/route a `LibraryItemResponse` by `kind` (`kind==="tv"` → show,
    else item): movie/music read `.item`, tv reads `.show`/`.seasons`. The
    shared helpers live in `web/src/lib/library-item.ts`. Never sniff fields
    (`"episode_count" in x`, `season_id != null`) to decide a kind.
-   When a show must be shown at show level (e.g. admin health missing
    metadata), consume shows, never episode piles.

### Rationale

A media item is a file; a TV show is a logical entity owning episodes.
Flattening them into one `ItemResponse` list pushed shape-sniffing into
every consumer and made each sibling page re-derive structure (the
"joined-table workaround"). A discriminated entry encodes the structure
at the API boundary, so the client switches on `kind` and the server
walks a show's subtree once.

## ADR-067: Multiprovider IDs & no-waste multi-source enrichment

Mariner records every provider id for every entity in a polymorphic
`provider_ids` registry and resolves identity through ids (IMDb-first
bridge + each provider's own id, decision D2) instead of fuzzy names;
existing `people`/`genres` MAR-024 deferrals are fulfilled additively.
Enrichment harvests **every relevant provider field for movies, TV
(shows/seasons/episodes), and music** — not a lossy subset (D8): genres
(id+name), companies/networks, country/region content ratings, status,
original language/country, dates, vote counts, translations, artwork,
trailers/videos (new `media_item_trailers` + `tv_show_trailers` +
`tv_season_trailers` tables), and remote ids. TV enrichment is
show-first: one provider fetch yields the full season+episode tree,
written by a single serial `EnrichShowFull` command, episodes matched
to local files by `(season_number, episode_number)`,
NFO/override-preserving, unmapped episodes skipped with a WARN (D3).
Movies keep the per-item path but the write persists the same breadth
(incl. trailers) via `EnrichItemFull`/`enrich_item`.

### Decisions

-   **`provider_ids` registry (migration `20260824000001`):** one row per
    `(entity_type, provider, provider_key)` — `entity_type` is one of
    `movie/show/season/episode/person/genre/company` and `entity_id` is
    **polymorphic**, so the table has **no SQL FK** and the column is a bare
    `String` (`NewProviderId.entity_id` — a deliberate ADR-024/030 exception
    recorded here: a typed newtype cannot exist for a column that references
    whatever table `entity_type` names; music artists/albums have **no**
    registry entity, the CHECK is the source of truth). The write-actor delete
    handlers are the enforcement point: every delete handler that removes one
    of those entity kinds issues a follow-up `delete_for_entity` on
    `provider_ids` (a deliberate exception to a mechanical `ON DELETE
    CASCADE`, documented in the migration). All writes go through the
    WriteActor; reads via `crates/core/src/models/provider_id/`.
-   **Per-field source priority (D1):** match-provider-wins,
    secondary-fills-nulls-only.
-   **IMDb-first bridge (D2):** identity is resolved through shared remote
    ids (TVDb remits IMDb + TheMovieDB.com + EIDR; TMDb remits `imdb_id` +
    `tvdb_id`), plus each provider's own id. No name matching for identity.
-   **Show-first pipeline (Phase 4):** a TV-library scan enqueues one
    `EnrichmentTask::Show` per show needing enrichment and **zero**
    per-episode `Item` tasks; `EnrichShowFull` writes the show, seasons,
    episodes (guarded), provider ids, and trailers in one serial command.
    Progress stays item-honest (D7): show tasks never inflate the item
    counters; `episodes_written` rides on `BulkEnrichmentProgress` and is
    surfaced on the scan-row UI. Movie/music libraries keep the per-item
    path. Admin `enqueue_show` enqueues a **single** `EnrichmentTask::Show`
    (per-episode `Item` tasks were dropped in review: they re-ran the same
    provider searches and re-clobbered the rows `EnrichShowFull` just wrote
    — the command's `episodes_written` reply already carries the accounting).
-   **TMDb per-season episode fan-out (D9):** serial, gateway-paced, and
    lenient — a failed `tv/{id}/season/{n}` call is WARNed and the season is
    kept without episodes (distinguishable from an empty result). It runs
    unconditionally for every season; the plan's rate-tier gate is a recorded
    deferral (an episode-less season is already visible via the WARN).
-   **Manual-resolve records ids (D4):** the manual apply paths route
    through the **full** write path (`EnrichShowFull` for shows,
    `EnrichItemFull` for movies), so a manual re-pick via a different
    provider is additive (no column clobber) and drops nothing (the
    Request-C parity fix).
-   **Id-only reconcile (Phase 7, no name matching):** `write_cast` /
    `write_crew` / `write_genres` / `write_companies` are id-first:
    collect the entity's provider id + remote ids, reuse an existing row
    that already claims any of them, seed every observed id, and only then
    create a new row. People collapse cross-provider via the harvested
    per-person IMDb id (TVDb `/people/{id}/extended`, TMDb `/person/{id}`
    — serial, lenient, rate-limit-aware). Genres reconcile per-provider
    by id only (TMDb and TVDb use different genre numberings; there is no
    shared genre id — an inherent data limitation), with one recorded
    exception: when id-first misses, the **name** is reused because
    `genres.name` is `UNIQUE` — unambiguous there in a way person/movie
    name matching never is (safe exception to the no-name-matching rule).
    Name reuse matches by **normalized** name (lowercase, punctuation/
    whitespace collapsed — "Science Fiction" ≡ "Science-Fiction"), since
    the two providers spell the same genre differently and exact-name
    reuse alone would duplicate genres across providers (amended
    2026-08-26). Companies are now first-class (`companies` +
    `media_x_company` join + provider ids + reconcile + delete cleanup)
    instead of being silently dropped.
-   **No-waste contract (D8) applies to movies and music equally** — not
    just TV: `EnrichItemFull` persists `status`/`tagline`/`budget`/
    `revenue`/`original_*`/`vote_*`, remote ids, genres, cast/crew, and
    trailers for movies; music keeps the classic `EnrichItem` (item
    linkage) but inherits the same extended columns. Show-level cast/crew
    are a **recorded deferral**: `EnrichShowFull` attaches the show's
    genres and companies to each matched episode (genre/person browse
    derives show membership from episode tags, MAR-019), but the show's
    own `characters[]`/`credits` are not persisted as show-level join rows
    — no show-level cast/crew tables exist yet (deferred; not silently
    dropped — the fields are harvested by the mappers and re-derivable).
-   **No config toggles (D5):** rollback is by merging phases in order
    (each is additive).
-   **Phase 6 dropped (2026-08-25):** the legacy dedupe/merge/backfill
    tooling is redundant — the system boots fresh on the id-first write
    path with zero legacy data, so duplicates/orphans cannot be created.

### Rationale

A single loose `provider_id` column per table cannot express
multi-provider provenance or cross-provider identity, and name matching
cannot prove identity (two unrelated movies can share a name). The
polymorphic registry + id-only reconcile makes enrichment additive and
idempotent: every encounter of an id chains to the same row, re-runs and
manual applies never clobber, and nothing is dropped that a provider
bothered to return. The no-FK exception is contained and enforced by the
single-writer architecture (ADR-014 write path; the WriteActor is the
single-writer exception per ADR-022) rather than spread across the
schema.

**Amendment (2026-08-29, production-issues Issue 1):** search-time
**cross-provider consensus** is a sanctioned exception to D2's
no-name-matching rule. When every match provider rejects its candidates as
ambiguous, the gateway aligns the rejected candidates across providers by
normalized title (+ year) and trusts a candidate returned by more than one
DISTINCT provider (details fetched from each contributing provider's own
candidate id). This is search-time disambiguation only — it never writes
identity: the chosen entry is persisted under its provider id in the
`provider_ids` registry, id-first as always. The name is used solely to
align candidates for agreement.

## ADR-068: Artwork variants (backdrop) + first-class local image cache

Mariner treats artwork as a first-class subsystem instead of a hotlinked
poster URL: every item keeps **poster + backdrop** art (episodes keep
their still), harvested per provider, persisted in a `media_item_images`
variant table, and served through a **local fetch-through cache** so the
UI works offline. The cache is derived data (origin URLs in the DB are
the source of truth), cleanup rides the existing `CacheCleaner` (ADR-016)
on item/library delete, and maintenance (eviction, orphan sweep, missing-
art backfill) is a `MaintenanceTask` wired to startup + scan-complete
today and to the roadmap's scheduled-jobs runner later.

### Decisions

-   **Variant table + denormalized read columns (A1/A2):** new
    `media_item_images` table (migration `2026…_artwork_images.sql`)
    stores every variant (kind, provider, url, width/height, language,
    score, sort) **and** the cache state (`content_type`, `cached_at`,
    `cached_size`). The existing `poster_url` columns plus a new
    `backdrop_url` column on `media_metadata`/`tv_shows`/`tv_seasons`
    stay the read fast-path so list DTOs never pay a group-join (the
    same trap the cast/crew rollup avoided) — the write path updates
    them from the best row per kind. `media_item_images` uses `ON
    DELETE RESTRICT` and is added to the FK-order delete cascades
    (ADR-011), not a new cascade exception.
-   **Cache is derived, deterministically (A3):** the file path is
    `{images.cache_dir}/{media_item_id}/{kind}` — no extension, content-
    type from the row — so cleanup is one `remove_dir_all` per item,
    identical to the per-item subtitle/trickplay dirs `CacheCleaner`
    already removes (it gains the images dir). Eviction = delete file +
    clear `cached_*`; a changed origin URL (re-enrich) simply writes a
    new row.
-   **Providers harvest `images` (the ADR-067 scaffold becomes real):**
    TMDb deserializes `backdrop_path` (already in every payload we
    fetch — zero extra requests); TVDb calls `series/{id}/artworks` /
    `movies/{id}/artworks` (one lenient call, the `people/{id}/extended`
    pattern) resolving the type map via `artwork/types` — **never
    hardcoded type IDs** (A4, anti-fabrication); NFO gains Kodi
    `<fanart>`. The kind vocabulary is poster/backdrop/still: TVDb's
    `artworks` response also yields `still`/`thumbnail` entries, which are
    kept as `still` rows (episode frames double as poster fallbacks for
    items). iTunes/MusicBrainz stay poster-only (no landscape art).
    The `ArtworkFetcher` trait is implemented on TMDb + TVDb as the
    on-demand **refresh** path for the picker; detail flows keep riding
    `MatchProvider::fetch_details`.
-   **Movie `still_url` fix (A5):** the historical "still_url ≈
    backdrop/poster" binding is removed — movies write a real
    `backdrop_url`; `still_url` stays NULL for movies and remains
    episode-only.
-   **Serving (Phase 2):** `GET /api/v1/items/{id}/images/{kind}` —
    auth-gated, OpenAPI-annotated, reusing the `serve.rs` helper. Cache
    hit → serve; miss → fetch the origin URL through the shared
    rate-limit-aware `HttpClient`, validate the content-type is an
    image, store, serve; origin failure → 302 to the origin (the client's
    fallback). A bounded semaphore caps concurrent origin
    fetches; per-key in-flight dedupe prevents double-fetch. The web
    client points `ArtImage` at the local route and the CSP is
    `img-src 'self' https: data:` — `https:` is required so the proxy's
    302-to-origin fallback (no row, fetch failure, `enabled = false`)
    and the still-hotlinked cast/crew headshots render instead of
    showing as broken images; the local cache is a progressive fill, not
    a hard block.
-   **People headshots (regression fix, 2026-08-27):** the one image
    class the proxy did not serve was people — `headshot_url` hotlinked
    and blocked by the strict CSP. `people_images` (migration
    `20260827000002_people_images.sql`) gives people the same
    variant-row shape as the three owner tables (only the owner key
    column differs); `GET /api/v1/people/{id}/images/headshot` serves
    through the cache (fill-through on miss, 302 to the stored URL for
    legacy people), the DTOs rewrite `headshot_url` to the local route,
    and the write path (reconcile_people, covering cast + crew) upserts
    a `headshot` row per headshotted member AND refreshes
    `people.headshot_url` — including REUSED people, so a person who
    a headshot on a later enrichment is healed (a single
    VALUES-CTE update, guarded to skip no-ops; scalar subqueries rather
    than `UPDATE ... FROM` so system-linked SQLite < 3.33 works).
    `ImageMaintenance` sweeps people rows like the other three tables.
-   **Config (A7):** new `[images]` section — `cache_dir`, `enabled`
    (false → DTOs return origin URLs and the proxy 302s to origin),
    `max_concurrent_downloads`, `max_cache_mb`, `prefetch` — following
    the `[downloads]`/`[hls]`/`[trickplay]` pattern (env vars
    `MARINER_IMAGES__*`, defaults under `./data/images`), exposed via
    the admin settings store, synced to `mariner.toml.example`.
-   **Cleanup split (A6):** synchronous `CacheCleaner` for item/library
    deletion; a `MaintenanceTask` (`ImageMaintenance`: orphan sweep,
    size-cap LRU eviction) for sweeps — run from startup + a daily loop
    today (the existing `main.rs` interval-loop pattern, alongside the
    download/subtitle/activity-feed loops), by the roadmap's scheduled-jobs
    runner later (recorded deferral, the trait is the seam).
-   **No TTL for images:** unlike downloads, artwork is long-lived;
    eviction is size-capped LRU + orphan sweep, and re-enrichment with a
    changed URL refreshes naturally via the unique constraint.
-   **No backfill (2026-08-27):** the repo is pre-alpha with no legacy
    data, so the maintenance pass has no seeding/backfill step — the
    cache starts clean and every item gets rows at enrichment. The
    plan's backfill item is dropped.
-   **Per-row cache path (2026-08-27, Phase 5 refinement):** the
    deterministic path is `{images.cache_dir}/{owner_id}/{kind}/{image_id}`
    — the row id disambiguates variants of the same kind now that the art
    picker serves every poster/backdrop through the cache (two rows of one
    kind must never share a file). The per-owner dir stays the
    `CacheCleaner` unit.
-   **Art picker (Phase 5, 2026-08-27):** `GET /items/{id}/images` lists
    every variant (with best-of-kind `selected`); `GET
    /items/{id}/images/variant/{image_id}` serves one variant through the
    cache; `PUT /items/{id}/images/{image_id}/select` promotes a variant
    by writing a **metadata override** (`poster_url` / `backdrop_url` —
    `backdrop_url` joined `OVERRIDE_FIELDS`). Overrides are the right
    mechanism: the choice survives re-enrichment, the proxy's
    override-aware fallback serves it, and it lives outside the image rows
    so maintenance pruning can never delete it. Refresh (`ArtworkFetcher`)
    and local asset files (`poster.jpg` etc.) are deferred to the backlog
    — the picker covers the interactive path.

### Rationale

Hotlinking one provider URL makes the whole UI hostage to third-party
availability and gives designers a single portrait image to fake every
layout. Jellyfin's model — download at scan, serve locally, never
hotlink — is the industry answer, and Mariner can stage it: the proxy
cache needs zero migration (existing rows' URLs become the fetch source),
prefetch makes first render offline-safe, and the variant table is the
same cost now as a retrofit later (A1). The denormalized read columns
keep every existing DTO read path untouched and N+1-free (A2), the
single-writer architecture keeps the new table's writes inside the
WriteActor (ADR-014), and the `MaintenanceTask` seam means the roadmap's
scheduler finds the work already defined and tested rather than
inventing it.

## ADR-069: Playback serving — three-way plan, remux cache, HLS session lifecycle, audio passthrough & output codec

Playback is a three-way serving ladder — **direct play → remux (Direct
Stream) → transcode** — decided once in core and mapped to HTTP by the
API layer. `StreamService::serving_plan` (`crates/core/src/services/stream.rs`)
takes a `ServingRequest` (item, probed technical info, requested profile,
source identity, anchor) and returns a `MediaServePlan` — `Direct` (serve
the source file, Range-able), `RemuxComplete { path }` (serve the finalized
fMP4 through Range), `RemuxGrowing { handle }` (stream the still-growing
file chunked; `None` on a HEAD probe for an unbuilt target), or
`Transcode { profile }`. The `/items/{id}/stream` handler (and the guest
`/share/{token}/items/{id}/stream` variant) is a thin plan-mapper —
headers, Range responses, and body streaming only.

### Decisions

-   **The three-way decision lives in core (ADR-022):** direct play is the
    default when the browser can play the source; a profile-carrying request
    whose codecs are playable but whose container isn't (e.g. h264/aac in
    matroska) routes to remux; everything else — unplayable codecs, a
    `.failed` tombstone, an absent probe — falls to the transcode ladder.
    The plan is a core domain type: no HTTP/transport types cross into
    `crates/core` (the ADR-021/022 boundary).
-   **ADR-021 exception — `tokio_util::sync::CancellationToken` in the
    `RemuxRunner` core trait:** `RemuxRunner::remux` takes a
    `tokio_util::sync::CancellationToken` rather than a hand-rolled core
    type, so the re-anchor/shutdown cancellation wiring is the standard
    tokio idiom. Accepted and recorded here: tokio-util is a
    transport-neutral async utility (not HTTP/Axum), tokio is already a core
    dependency, and a bespoke cancellation type would add ceremony without
    value.
-   **The remux cache is anchor-keyed (MAR-119):** the key is
    `(item_id, source mtime, source size, start_seconds)` →
    `<remux.cache_dir>/<item_id>/<mtime>-<size>-<start_seconds>.mp4`. A
    changed source file gets a fresh key, and a resume/far-seek anchored at
    `start_seconds` is a distinct entry from a full play — ffmpeg fast-seeks
    to the anchor and the mp4 muxer rebases timestamps to ~0, so media time
    0 IS the resume point.
-   **Stream-then-finalize contract (WI-5 v2):** a first play spawns the
    remux as a background job and returns a `GrowingRemux` handle
    immediately — the route streams the partial file (chunked, no Range) and
    flips the SAME URL to Range serving once the `.done` marker appears (the
    player polls HEAD). A stale partial (file, no marker, no job — a crashed
    process) is never served; it is deleted and re-run. A re-anchor
    (different `start_seconds`) cancels the in-flight job; a closed player
    does NOT cancel its job — it finishes and becomes a rewatch cache-hit.
-   **`.failed` tombstone → transcode fallback:** a failed remux run writes a
    `.failed` marker beside the target; the decision layer routes those
    targets straight to transcode instead of re-spawning a doomed ffmpeg on
    every request. The tombstone is swept by the TTL cleanup pass (and, on a
    ~1 h cadence, so a transient failure retries the remux instead of
    languishing in the fallback).
-   **Guests consume, never build (share-token flows, 2026-08-29):** a guest
    stream request may use an existing cache entry (completed, or a job a
    privileged user already started) but never spawns a remux job
    (`may_build=false`) — an attacker holding a share link must not be able
    to mint anchor-keyed cache files or drive ffmpeg churn. An unbuilt target
    falls back to transcode (bounded by the transcode semaphore and the
    per-token guest stream rate limit, 120/min), and the per-item anchor cap
    (newest 3 completed entries) bounds disk growth for everyone.
-   **`[remux]` config + cleanup:** `cache_dir` (`./data/remux`),
    `max_concurrent` (2 — a semaphore bounds parallel subprocesses,
    ADR-015 surface), and `ttl_seconds` (7 days — the second-line eviction
    bounding disk growth, since a remuxed fMP4 is ~1× the source size). An
    in-flight map dedupes concurrent first-requests for the same target so
    two tabs on the same movie never remux twice.
-   **HLS pause watchdog (MAR-124):** when no `.ts` segment has been
    requested for `hls.pause_grace_seconds` (default 20 s), the session task
    SIGSTOPs the transcode (5 s tick). Playlist polls deliberately do NOT
    count as activity: a paused hls.js client keeps polling the playlist,
    and that must not defeat the pause. The next segment request SIGCONTs
    the transcode. Safe by construction: with `-hls_list_size 0` referenced
    segments are immutable, so a mid-write SIGSTOP can never serve a partial
    segment.
-   **Slot semantics + teardown grace (MAR-123, amended 2026-08-29 for M5):**
    the global and per-user transcode permits are held by the session task
    and released when the transcode ends or the watchdog tears the session
    down. While the transcode is SUSPENDED (pause watchdog, WI-2) the permits
    are RELEASED — a paused tab must not pin the single global slot
    (forty-five-fc Medium: with the default `max_concurrent_sessions = 1` one
    paused tab previously blocked every other HLS session). On the next `.ts`
    request the session task re-acquires both permits (bounded 5 s per pause
    tick, retried) and only then SIGCONTs — a running transcode always holds
    its permits. An abandoned paused session is torn down after
    `teardown_grace_seconds` (default 180 s), releasing its slot, so a paused
    tab can delay but never permanently pin the single transcode slot (the
    bounded slot wait + per-user caps bound the rest).
-   **Completed-session reaping (MAR-123, Fix D):** the session task
    outlives the transcode; a completed session's dir is reaped after
    `teardown_grace_seconds` instead of lingering until the TTL cleanup, and
    the task exits only via a watchdog abort (idle or cancelled).
    `end_session` removes the session dir itself (no task delegation, Fix
    E). Teardown always drops the segment-dir + source-file page caches
    first (Fix B), then removes the dir and deregisters.
-   **Audio passthrough (MAR-127):** when the source's primary audio codec
    is in `hls.audio_passthrough_codecs` (**empty by default since Issue 12 —
    desktop Chrome's MSE has no AC-3 decode path, so a non-empty whitelist
    makes hls.js filter out every variant and playback hangs; passthrough is
    OFF unless the deploy explicitly whitelists codecs for clients that can
    carry the bitstream — Safari, TV apps**), the ladder emits per-variant
    `-c:a copy` instead of a 128k AAC stereo re-encode, preserving the
    original 5.1 bitstream. The auto-generated master playlist's `CODECS`
    attribute advertises the real codec (ac-3/ec-3), so hls.js and other
    players filter out variants they can't decode — no client-side codec list
    to keep in sync. dts/truehd stay AAC (no browser MSE support; TrueHD can't
    mux to TS). New `SettingKind::StringList` (comma-separated admin text
    field; env var / JSON value as an array).
-   **Output video codec (MAR-128):** the ladder's encoder follows
    `hls.output_video_codec` — `h264` (always-available default), `hevc`, or
    `av1`. HEVC/AV1 are hardware-only (the artifact's software encoders are
    far too slow for a live ladder) and gated by a per-codec startup probe;
    any failure — no mechanism, unsupported codec×mechanism pair, or failed
    probe (e.g. av1_vaapi on the NAS's VCN-2) — fails CLOSED to the H.264
    ladder. `hot: false` — restart to apply. Full-GPU VAAPI ladders
    (`-hwaccel_output_format vaapi` + `scale_vaapi` per tier, MAR-125) are
    gated by `hls.full_gpu_ladder` (default true), retrying down to the CPU
    chain (same encoder, auto-download) then software at startup.

### Rationale

The three-way ladder spends CPU only when the browser can't play the source
itself: direct play stays the zero-cost default, remux covers the common
"codecs playable, container not" case with `-c copy` (no re-encode), and
transcode is the universal fallback. Making the remux cache a pure function
of (source identity, anchor) turns every rewatch/resume into an instant cache
hit while the TTL bounds disk growth, and putting the decision in core keeps
the HTTP layer a dumb plan-mapper (ADR-021/022). The HLS lifecycle work turns
a fire-and-forget transcode into a supervised, reaped session: the pause
watchdog stops burning CPU for a paused tab, teardown grace bounds how long
completed/abandoned sessions hold the single slot, and the per-codec output
probes make the new config surface fail-closed.
