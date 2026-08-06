# Architecture Decisions

## ADR-000: Toolchain convention
Cargo only, stable channel. No nightly features without a new ADR.
Run `cargo fmt --all` before every commit.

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


## ADR-002: Web framework -- Axum
Chosen over Actix-web for tighter tokio/tower integration (needed for
streaming middleware and range-request handling) and a smaller macro
surface area to reason about. Revisit only via a new ADR, not ad hoc
inside a task.

## ADR-003: Database -- SQLite via sqlx
- Metadata store: SQLite (single-file, matches the single-binary /
  low-footprint goal)
- Query layer: sqlx, compile-time checked queries where the query is static
- Migrations: sqlx-cli migrations in `migrations/`, applied on startup
- No ORM (Diesel, SeaORM) -- sqlx's macro-checked raw SQL keeps `core`
  lightweight and avoids introducing a second query DSL

## ADR-004: Direct-play-first scope
Phase 1 ships headless scanning + direct play only. No transcoding, no
hardware acceleration, no Live TV/DVR. Do not scope-creep a task into
Phase 2 territory without updating `.agents/tasks.md` first.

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

## ADR-007: Licensing -- dual MIT / Apache-2.0
Standard Rust ecosystem convention. Keeps the project maximally reusable
and signals real open source, not source-available-with-strings.
`LICENSE-MIT` and `LICENSE-APACHE` both live at repo root.

## ADR-008: Donations, not paywalls
No feature ever sits behind a paywall in the core project. A donations
link (GitHub Sponsors or Open Collective -- pick one before Phase 1 ships)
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
not a hard dependency -- swap the endpoint and model name in whatever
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
(tools and services) unless 100% necessary -- even then, mention them in
docs (`.md` files), not in-code comments, unless truly needed.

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

## ADR-013: Testing is mandatory
Even when a task doesn't strictly mention testing, write solid test cases
for all happy flows and edge cases with proper titles -- unless there's a
strong reason tests aren't needed, in which case request permission to
drop them and only do so once approved.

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

## ADR-015: Maintaining config integrity
When creating, updating, or removing any config, carefully check and
update every reference to that config across context.md, all crates,
and documentation -- in-code comments and documentation files alike.
This includes all code, test cases, config templates, etc.

Start by searching for existing use cases of current config keys, and then ensure
that the updates (addition, alteration, or deletion) reflects in all places.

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

---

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

If a handler begins orchestrating multiple repositories or providers, that logic belongs in a service.

---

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

---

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

---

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

---

## ADR-026: Constructors represent invariants

Constructors exist to guarantee valid domain objects.

When creating complex objects:

- Simple types may expose `new()`.
- Types with many optional fields should expose a builder.
- Invalid objects must not be constructible.

Never expose public mutable fields simply to make construction easier.

The compiler should enforce domain invariants wherever practical.

---

## ADR-027: Services own one business capability

Each service should represent one business capability.

Examples:

- `ScannerService`
- `LibraryService`
- `MetadataService`

Avoid "mega services" that gradually absorb unrelated responsibilities.

If a service begins handling multiple independent capabilities, split it into smaller services before complexity accumulates.

Service boundaries should reflect business concepts rather than implementation details.

---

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
   (system → auth → users → libraries → items → search → genres → people
   → shows → music → streaming → subtitles → playback → favorites →
   collections → smart-playlists → metadata → enrichment → share-tokens
   → share -- this order is the reading order in the Scalar UI sidebar).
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
that journey, not at the end.

---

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

---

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

1. **25 id newtypes** (see `domain.rs`), each wrapping `String`,
   generated via `XxxId::new()` (`uuid::Uuid::now_v7`). `parse_str()`
   validates **and canonicalizes to hyphenated lowercase** UUID format
   (`ModelError::InvalidId`, 422 at the API) — input like
   `urn:uuid:...`, `{braced}`, or simple (no-hyphen) forms is accepted
   by the uuid crate's parser but is normalized before storage so
   equality comparisons and foreign-key lookups always match.
2. **Every repo INSERT binds `XxxId::new()` as `?1`** with `id` in the
   column list; `RETURNING id` returns the bound value. Tables without
   an id column (sessions, share_tokens — token PKs; user_libraries —
   composite PK) are unchanged.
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
8. **v7 vs v4 split**: every **entity id** (25 newtypes in `domain.rs`)
   uses v7 via `XxxId::new()` → `Uuid::now_v7()`. Security **tokens**
   (sessions, share tokens, HLS keys) use v4 via bare
   `Uuid::new_v4().to_string()` — they live in tables without an `id`
   column (token is the PK), are never foreign-keyed by an entity, and
   benefit from maximum randomness.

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

---

## ADR-031: Web UI — mono-repo React SPA, OpenAPI-generated client

The web UI (MAR-074) is a **React single-page app in the same repo** under
`web/`, served by the mariner binary in production and proxied through Vite's
dev server in development. Decisions, in the order they were made:

1. **Mono-repo.** `web/` lives alongside `crates/` in this repository. The
   `Cargo.toml` workspace does not touch `web/`; the Rust toolchain rule
   ("Cargo only") is scoped to `crates/`. `web/` gets its own pnpm-managed
   package with comparable discipline: strict TypeScript, ESLint, Vitest.
2. **React, not a Rust-UI framework.** React + React DOM on Vite. No
   Next.js/Remix (SSR buys nothing for a self-hosted single-page media
   server), no React Native yet. Rust-UI frameworks (Leptos/Dioxus/Yew)
   were rejected: less mature ecosystems, a second Rust learning curve, no
   user-facing benefit.
3. **OpenAPI-generated client, no hand-written API types.**
   `bin/gen-openapi.sh` dumps the compile-time utoipa spec (via the binary's
   `--dump-openapi` flag) into `openapi/spec.json` (checked in).
   `openapi-typescript` regenerates `web/src/types/api.ts` from it. This
   extends ADR-028's never-drift guarantee to the frontend: one spec, two
   consumers. Generated files are never hand-edited.
4. **Binary serves the SPA.** The binary serves `web/dist/` at `/` with an
   index.html fallback for client-side routes. An `/api/*` catch-all runs
   before the fallback so unmatched API paths return the standard JSON 404
   (never index.html). `web/dist` is a fixed convention — no config field
   (see the plan's §8.3). A missing build is a startup warning, not a
   failure (dev workflows run Vite instead).
5. **Same harness, extended.** One `.agents/` directory, one ADR sequence,
   one task list. Frontend conventions (component structure, codegen
   workflow, testing) live in this ADR and the MAR-074 plan — not a
   parallel doc set.
6. **Session model: httpOnly cookie, no client-side tokens.** The SPA rides
   entirely on the MAR-032 session cookie. `GET /auth/me` on mount decides
   login vs. home; 401 redirects to /login. No token in memory,
   localStorage, or sessionStorage. This is a consequence of the server-side
   session model, not a frontend invention.
7. **Real-time via SSE.** `GET /api/v1/events` (MAR-048) is the live bridge;
   the UI patches TanStack Query caches on incoming events instead of
   polling. Wiring the feed UI is deferred with the feature pages.

### Implications for future tasks

- A backend change that alters routes, DTOs, or error variants MUST run
  `bash bin/gen-openapi.sh` and `cd web && pnpm run codegen` and commit
  both regenerated files — same discipline as `mariner.toml.example` sync
  (ADR-015) and the router table in `.agents/context.md` (ADR-028).
- New frontend pages follow the existing `web/src/pages/` + `routes/*.routes.ts` +
  `hooks/` + `lib/api.ts` pattern and must keep TypeScript strict and lint-clean
  (`scripts/verify.sh` gates the web package).
- Verification is scoped per changed package (ADR-032): web-only changes
  skip the cargo gates and vice versa; an API-surface change implies web
  typecheck so a stale generated client cannot go green.
- The Docker image and single-binary tarball both ship `web/dist/`; a
  feature that changes the frontend must keep both build paths green.

### Frontend conventions

Every frontend contribution must follow these rules. They are enforced by
`pnpm run lint` and `pnpm run typecheck`, which gate every task via
`scripts/verify.sh` (ADR-032); violations block merge. Never disable a
lint rule to silence a warning — fix the violation.

**Imports** — always use the `@/` path alias, never relative `../` paths.
The alias maps to `web/src/` (configured in `tsconfig.json` + `vite.config.ts`).
Example: `import { Button } from "@/components/ui/button"`.

**Type imports** — use `import type` for type-only imports
(`consistent-type-imports` with `fixStyle: "separate-type-imports"`).
Example: `import { useState } from "react"; import type { FormEvent } from "react";`

**Type safety** — zero tolerance for type escapes:
- `no-explicit-any` (error). Use `unknown` and type guards.
- `no-non-null-assertion` (error). Use explicit null-checks or `assertOk()`.
- `no-unnecessary-type-assertion` (error). Remove casts that the type system already covers.

**API client** — `web/src/lib/client.ts` exports a structured client grouped by
domain (`client.auth.me.get()`, not `api.GET("/api/v1/auth/me", {})`). Add
new groups and methods as endpoints are consumed. The low-level `api` export
from `lib/api.ts` is available for one-off calls but the structured client is
preferred for everything used in hooks and components. No raw `fetch()` to
API endpoints from components or hooks; no hand-written API shape interfaces.

**OpenAPI result unwrapping** — use `assertOk()` from `lib/api.ts` instead of
`data!`. `assertOk` throws the error object on failure and asserts `data` is
present, satisfying the type checker without a non-null assertion.

**Promises** — no floating promises (`no-floating-promises`, error). Use
`void` for fire-and-forget calls inside non-async callbacks (e.g. `void
navigate(...)` in a `useEffect`). Use `await` in async functions.

**Testing** — Vitest + React Testing Library. Mock the `client` (not the raw
`api`) at the module level with `vi.mock("@/lib/client")`. Test files are
**co-located with the code** (`Component.test.tsx` beside each component —
render-smoke level for primitives, behavior level for pages/hooks) — there is
no central `tests/` dir; shared setup lives in `src/test/setup.ts`.
Every new hook, component, and route gets a test.
Pattern: render with a fresh `QueryClient` in a `QueryClientProvider`;
routes are tested inside a `createMemoryHistory`-backed router that mirrors
the app's route nesting. Tests that exercise the real session path mock
`@/lib/demo-mode` → `{ DEMO_MODE: false }`.
Use `as unknown as` for mock values that don't satisfy the full
`UseQueryResult` union — it's explicit about the partial match.

**Component structure** — `web/src/components/ui/` for shadcn-style primitives
(button, input, label, card). Feature components go in `web/src/pages/`
co-located with their page. Shared hooks in `web/src/hooks/`.

**Generated files** — `openapi/spec.json` and `web/src/types/api.ts` are
generated artifacts; never hand-edit them. A backend change that alters
routes, DTOs, or error variants MUST run
`bash bin/gen-openapi.sh && cd web && pnpm run codegen` before verifying and
commit both regenerated files (ADR-028). `api.ts` is gitignored from ESLint
but type-checked.

**Styling** — Tailwind v4 utilities composed via `cn()` (tailwind-merge).
No CSS modules, no inline style objects for layout, no hand-rolled
classname concatenation.

**Strings** — user-facing strings live in a single module (i18n-ready per
MAR-074) even while the UI is English-only; MAR-088 will swap the module
rather than hunt through components.

**Dependencies** — add new npm dependencies only when justified; prefer the
already-pinned stack (React 19, TanStack Query/Router, Tailwind v4,
openapi-fetch, Radix primitives) over a new library for a common need.

---

## ADR-032: Monorepo change scoping — verification and task discipline

The repo is two packages (Rust workspace + pnpm web app) behind one agent
harness. Running the full gate for every change made web-only tasks pay
for Rust verification and vice versa. Change scoping makes the harness
monorepo-aware instead of Rust-with-React-on-top.

1. **Scope classes.** `scripts/verify.sh` maps changed paths (staged +
   unstaged vs HEAD, plus untracked files) to classes:
   - `rust` — `crates/`, root `Cargo.toml`/`Cargo.lock`,
     `rust-toolchain.toml`, `migrations/`, `mariner.toml.example`, `bin/`
     → cargo check, fmt, clippy, test.
   - `web` — `web/` (`web/dist` and `web/node_modules` are gitignored)
     → pnpm typecheck, lint, test, build.
   - `bridge` — `crates/api/`, `openapi/`, `bin/gen-openapi.sh` → runs on
     top of `rust` and implies the `web` typecheck+lint tier: an
     API-surface change must prove the regenerated client compiles.
   - `docs` — `docs/`, `.agents/`, `README.md`, `Dockerfile`, `LICENSE-*`
     → no code gates.
2. **Forgotten-codegen guard.** When `bridge` scope is active but neither
   `openapi/spec.json` nor `web/src/types/api.ts` changed, verify prints a
   warning (not a failure — handler-only refactors inside `crates/api` are
   legitimate) reminding to run `bash bin/gen-openapi.sh && cd web && pnpm
   run codegen`. ADR-028/031 still require the regenerated files to be
   committed with the change.
3. **Escape hatches.** `--all` runs every gate regardless of the diff;
   `--scope=rust|web|all` forces a scope; `--base=<ref>` diffs against a
   given ref (CI). An empty or docs-only diff exits 0 with a message.
4. **Task-level scope tags.** Tasks under `## Active` carry a `Scope:` line
   (backend / frontend / mixed / infra). The agent reads it before starting:
   it decides which verification gates and which doc-sync checklist in
   AGENTS.md apply when the task finishes.
5. **Supersedes the blanket rule.** The earlier "run the full `verify.sh`
   after every change" is replaced by scoped verification. The full gate
   stays available via `--all` — e.g. before a release or when a change
   legitimately spans both packages.

---

## ADR-033: Web UI code organisation — components, state, theming, i18n

The anchor designs landed (`designs/`); Phase 3 (MAR-076 → MAR-097) will add
dozens of screens on top of the MAR-074 shell. ADR-031 owns the mechanical
conventions (imports, types, lint rules, testing, styling rules); this ADR
owns the **architecture contract** so every screen follows one shape and the
app stays maintainable for years: component shape, state ownership, hooks vs.
context, Tailwind theming, and i18n readiness. Decisions reference what
already exists in `web/` — this codifies the pattern, it does not invent one.

1. **Components are short, presentational, and state-light.** A component is
   a function of its props; it does not fetch data. Data hooks are called at
   the page level (`pages/`); presentational components receive data via
   props. A component is a smell to split at ~150 lines of JSX or ~3
   `useState` calls — a screen with many states is a sign to decompose into
   sub-components, never to build one config-heavy component. No prop
   drilling beyond 2 levels: compose an intermediate component instead. `cva`
   variants (the existing `buttonVariants` pattern) express visual variants;
   boolean props don't (no `isPrimary && isLarge` combos).

2. **State ownership ladder — decide in this order.**
   - Server state → TanStack Query via a custom hook (`hooks/use-*.ts`);
     components never call `client.*` directly.
   - URL-persistent view state (pagination, filters, selected season, search
     query) → TanStack Router search params — deep-linkable and shareable,
     never `useState`.
   - Ephemeral UI state (menu open, hover, tab) → `useState` in the component.
   - Cross-cutting client state (theme, locale, session identity if needed) →
     React context + a `useXxx()` hook.
   - Everything else: derive or lift. **No global client store** (no Redux /
     Zustand / Recoil). Adding one requires a new ADR with a written reason.

3. **Hooks by default, context by exception.** Custom hooks are the default
   for anything reusable (data access, behavior, derived values) — hooks
   compose. Context is reserved for state that is global across many screens
   AND read-heavy AND low-churn AND not already in the query cache. One
   context per concern, each with its own provider and a `useXxx()` hook that
   throws when used outside its provider. Anti-patterns, explicitly banned:
   context for server data (belongs in the query cache), context for
   per-page state, context used to bypass prop-drilling (compose instead).

4. **One hook per domain surface; query keys centralized.** Every data fetch
   wraps TanStack Query; mutation hooks invalidate the exact query keys they
   affect. Query keys are exported constants/helpers from one module (the
   `["auth", "me"]` pattern in `hooks/use-auth.ts` is the model) so
   invalidation cannot drift. The SSE event stream patches the query cache
   through one dedicated hook/module — never scattered `EventSource`
   instances in pages.

5. **Theme tokens: semantic names, one source of values.** All colors are
   semantic tokens defined once in `index.css` via `@theme inline` mapping
   CSS variables (the existing shadcn-style set: `background` / `foreground` /
   `card` / `primary` / `secondary` / `muted` / `destructive` / `border` /
   `input` / `ring` + `--radius`). **The values are owned by
   `designs/design-system.md` §3** (base→`background`, surface→`card`, text/primary→
   `foreground`, text/secondary→`muted-foreground`, accent→`primary`, …); a
   new token (e.g. `elevated`, `overlay`) is added to `design-system.md` and
   `index.css` together. Components never hardcode hex and never use
   arbitrary-value utilities (`bg-[#…]`) except design-approved one-offs.
   The current `prefers-color-scheme` toggle is provisional: Mariner is
   dark-first (design-system.md); when designs land, the token *values* change in
   `index.css` only — component class names stay identical.

6. **i18n readiness — one strings module, no literals in JSX.** All
   user-facing strings live in `lib/strings.ts` (English-only values now),
   keyed by semantic path (`strings.home.continueWatching`), with
   parameterized copy as small functions (`t.resume({ time })`). Components
   import from that module only — no string literals in JSX, no
   concatenation of UI copy. This module is the single swap point when
   MAR-088 lands (a framework provider replaces it; components untouched).
   Dates and relative times use `Intl` with a locale value — never
   hand-rolled formatting. Copy stays short and plural-safe to survive +40%
   length in other languages (design.md §13). No i18n framework is introduced
   by this ADR — the module contract is the preparation.

7. **File & naming conventions (extends ADR-031).** `components/ui/` =
   stateless primitives only (no data fetching; `cn`/`cva` only); `pages/` =
   pages + co-located page-scoped components, organized **by user flow**
   in subdirectories (`auth/`, `shell/`, `browse/`, `collections/`,
   `activity/`, `player/`, `downloads/`, `admin/`, `guest/`, `setup/`,
   `meta/`, `errors/`, `party/`); `routes/` = route definitions, one
   `*.routes.ts` per user flow, composed in `router.ts` (never page code);
   flow components group the same way under
   `components/` (on top of `ui/`); `hooks/` = shared hooks;
   `lib/` = non-React utilities (`api`, `client`, `utils`, `strings`,
   query keys, `demo-mode`); `types/` = generated API types only. One
   component per file, file named after the component; hooks `use-*.ts`;
   tests co-located next to the code (`Component.test.tsx` / `Page.test.tsx`).
   **Rule of two:** a component/hook moves from
   route-scoped to shared only when a second screen needs it — premature
   abstraction is the failure mode, not duplication.

8. **Performance — boring, correct defaults.** Components are cheap;
   state sits near its use. No premature memoization: `useMemo`/`useCallback`
   only when measured or when identity matters for a memoized child or effect
   dependency — prefer restructuring over memoizing. Query defaults are set
   once centrally (`main.tsx`: staleTime 30s, retry 1) and tuned per query.
   Route-level code splitting: heavy flows (player, admin) are lazy-loaded
   via `lib/lazy.ts` + the root Suspense boundary; add new flows to the lazy
   set when they grow past the eager bundle's budget.

9. **Every addition is tested (ADR-031) — presentational shape keeps it
testable.** Hooks/components/routes get Vitest + Testing Library tests;
   tests mock the `client` at module level, never the network. Because
   components are props-in/JSX-out, they are trivially testable — this is a
   maintenance property, not just a style rule.

10. **Pages consume hooks; mock is a hook implementation detail.** Pages
    never import values from `lib/mock` (or `client`) — they consume
    `hooks/use-*.ts`, one per domain surface. Until the API swap, hooks
    return typed fixtures via `useQuery` + `initialData` (synchronous, no
    loading flash); the swap then replaces queryFn bodies and deletes
    `initialData` without touching pages. Type-only imports of fixture
    types are allowed in components (they're the props contract).
    `DEMO_MODE` is confined to the auth/session boundary (use-auth,
    AuthGuard, auth-page redirect effects) — data hooks and content pages
    never branch on it.

11. **Query keys are centralized.** All keys live in `lib/query-keys.ts` as
    exported helpers per domain (`authKeys.me`, `itemKeys.detail(id)`, …) so
    invalidation cannot drift. New domains add keys there, never inline.

12. **Content states come from shared components** (design-system.md §10).
    Pages render loading/empty/error via `Skeleton`, `EmptyState`, and
    `ErrorState` — never hand-rolled per-page state UIs. Route-level
    Suspense fallback is `RouteFallback`.

13. **A11y is part of "screen done"** (design-system.md §13). The shared kit
    owns it: `Dialog` moves/traps/restores focus, sliders are
    keyboard-operable with `aria-valuetext`, toasts use `aria-live`, and
    `prefers-reduced-motion` is respected globally in `index.css`. Every new
    screen gets the checklist: keyboard-walk the page, verify focus
    management, check aria-labels on icon-only buttons, confirm contrast is
    token-based.

14. **Mutations (landing with the API swap):** `useMutation` per write,
    cache patch through the `lib/query-keys.ts` helpers, optimistic updates
    for favorites/collections/playback, invalidation by exact keys. The SSE
    stream patches the query cache through one dedicated hook/module — never
    scattered `EventSource` instances (see ADR-031 §7).

### How to add a new screen (checklist)

1. Add the route in `routes/<flow>.routes.ts` (path, parent, component);
   compose it into the tree in `router.ts`.
2. Create the page in `pages/`; it owns the data hooks.
3. Add `hooks/use-*.ts` for each fetch/mutation (query keys + `client`);
   never call the client or `lib/mock` from the page directly. Until the
   API swap, the hook returns a typed fixture via `initialData`.
4. Compose presentational components; extract to shared only on second use.
5. Pull every string from `lib/strings.ts` — no literals in JSX.
6. Use theme-token utilities only.
7. A11y checklist: keyboard-walk, focus management, aria-labels on
   icon-only buttons, token-based contrast.
8. Test co-located next to the page (`Page.test.tsx`, render-smoke minimum);
   verify with `pnpm run lint && pnpm run typecheck && pnpm run test`
   (verify.sh web gate).

### Implications for future tasks

first integration of the anchor designs MUST establish the contract's
  foundations before screens: create `lib/strings.ts`, re-map `index.css`
  token values to `designs/design-system.md` §3, and keep the page→hook→client
  split. Treat that as an explicit first step of the integration task.
- Phase 3 frontend tasks (MAR-076 → MAR-097) follow this contract; ADR-031's
  lint gates enforce the mechanical rules, ADR-033's architectural rules are
  enforced at review.
- Introducing a global state library, a non-Tailwind styling approach, or an
  i18n framework before MAR-088 each requires a new ADR with a written
  rationale.
