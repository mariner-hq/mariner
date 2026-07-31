# ADR Compliance Plan

Goal: achieve 100% compliance with ADRs 020–027. Each step is atomic, ordered
by dependency, and includes exact file paths and before/after examples.

Estimated total: **17 steps** across **5 phases**.

---

## Status

| Phase | Status |
|---|---|
| Phase 0: ADR-020 fix | ✅ **COMPLETE** (2026-07-31) |
| Phase 1: Domain types (ADR-024) | ✅ **COMPLETE** (2026-07-31) |
| Phase 2: Service layer (ADR-021/022/027) | ✅ **COMPLETE** (2026-07-31) |
| Phase 3: Module encapsulation (ADR-023) | ✅ **COMPLETE** (2026-07-31) |
| Phase 4: Constructors (ADR-026) | ✅ **COMPLETE** (2026-07-31) |
| Phase 5: Domain events (ADR-025) | ✅ **COMPLETE** (2026-07-31) |

---

## Phase 0: ADR-020 Fix (Undo Over-Engineering)

These 10 functions had exactly 3 total parameters (pool + 2 domain params)
and were converted unnecessarily. The ADR threshold is "beyond three" — these
are at three, not beyond it.

### Step 0.1 — Revert `media_item` param structs (4 structs)

**File:** `crates/core/src/models/media_item.rs`

Delete these structs and restore flat parameters:

| Struct to delete | Restore to |
|---|---|
| `FindByPathAndLibrary` | `(pool, path, library_id)` |
| `MarkMissing` | `(pool, id, missing_since)` |
| `MarkMissingBatch` | `(pool, ids, missing_since)` |
| `CountSearchByTitle` | `(pool, query, media_type)` |

Update all call sites in:
- `crates/core/src/models/media_item.rs` (tests)
- `crates/core/src/scanner.rs` (scanner + scanner tests)
- `crates/api/src/routes/search.rs` (handler)

### Step 0.2 — Revert `metadata_override` param structs (3 structs)

**File:** `crates/core/src/models/metadata_override.rs`

Delete these structs and restore flat parameters:

| Struct to delete | Restore to |
|---|---|
| `FindOverride` | `(pool, media_item_id, field_name)` |
| `ClearOverride` | `(pool, media_item_id, field_name)` |
| `DeleteOverrideParams` | `(pool, media_item_id, field_name)` |

Update all call sites in:
- `crates/core/src/models/metadata_override.rs` (internal call from `clear_override`, `apply_override`, and tests)

### Step 0.3 — Revert `collection` param structs (3 structs)

**File:** `crates/core/src/models/collection.rs`

Delete these structs and restore flat parameters:

| Struct to delete | Restore to |
|---|---|
| `UpdateCollectionName` | `(pool, id, name)` |
| `RemoveCollectionItem` | `(pool, collection_id, media_item_id)` |
| `ReorderItems` | `(pool, collection_id, ordering)` |

Update all call sites in:
- `crates/core/src/models/collection.rs` (tests)

**Verification gate:** `cargo test --workspace && bash scripts/verify.sh`

---

## Phase 1: Domain-Specific Types (ADR-024)

Add newtype wrappers for every domain ID. This prevents accidental `i64`
swapping between different entity types and makes service signatures
self-documenting.

### Step 1.1 — Create `crates/core/src/domain.rs`

New file. Define all newtype ID wrappers:

```rust
//! Domain primitives — newtype wrappers that make invalid states unrepresentable.

/// A library's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LibraryId(pub i64);

/// A media item's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub i64);

/// A user's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub i64);

/// A collection's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CollectionId(pub i64);

/// A genre's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GenreId(pub i64);

/// A person's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PersonId(pub i64);

/// A TV show's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShowId(pub i64);

/// A TV season's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SeasonId(pub i64);

/// An artist's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArtistId(pub i64);

/// An album's unique identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AlbumId(pub i64);
```

Add `impl From<i64>` and `impl Display` for each. Also add `sqlx::Type<i64>`
impls so these can be bound directly in queries. Provide `as_i64()` getter.

### Step 1.2 — Register `domain` module in lib.rs

**File:** `crates/core/src/lib.rs`

Add `pub mod domain;` and `pub use domain::*;`.

### Step 1.3 — Update model structs to use newtypes

**Files to change (13 files):**
- `crates/core/src/models/library.rs` — `Library.id: LibraryId`, foreign keys in other tables
- `crates/core/src/models/media_item.rs` — `MediaItem.id: ItemId`, `library_id: LibraryId`, `season_id: Option<SeasonId>`, `album_id: Option<AlbumId>`
- `crates/core/src/models/user.rs` — `User.id: UserId`
- `crates/core/src/models/collection.rs` — `Collection.id: CollectionId`, `Collection.owner_user_id: UserId`, `CollectionItem.collection_id: CollectionId`, `CollectionItem.media_item_id: ItemId`
- `crates/core/src/models/genre.rs` — `Genre.id: GenreId`, `MediaItemGenre.genre_id: GenreId`, `MediaItemGenre.media_item_id: ItemId`
- `crates/core/src/models/person.rs` — `Person.id: PersonId`, join tables
- `crates/core/src/models/tv_show.rs` — `TvShow.id: ShowId`, `library_id: LibraryId`
- `crates/core/src/models/tv_season.rs` — `TvSeason.id: SeasonId`, `show_id: ShowId`
- `crates/core/src/models/artist.rs` — `Artist.id: ArtistId`
- `crates/core/src/models/album.rs` — `Album.id: AlbumId`, `artist_id: ArtistId`
- `crates/core/src/models/media_metadata.rs` — `media_item_id: ItemId`
- `crates/core/src/models/metadata_override.rs` — `media_item_id: ItemId`
- `crates/core/src/models/error.rs` — update error constructors that take ID strings

**sqlx considerations:** Each newtype needs `sqlx::Type<sqlx::Sqlite>` + `sqlx::Decode<'_, sqlx::Sqlite>` + `sqlx::Encode<'_, sqlx::Sqlite>` impls. This is straightforward for `i64`-backed newtypes — delegate to the inner `i64`. Use a macro to avoid repetition:

```rust
macro_rules! newtype_id {
    ($name:ident) => {
        impl sqlx::Type<sqlx::Sqlite> for $name {
            fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
                <i64 as sqlx::Type<sqlx::Sqlite>>::type_info()
            }
        }
        // ... Decode + Encode impls delegating to i64
    };
}
```

Also need `sqlx::FromRow` adjustments — any struct with `#[derive(sqlx::FromRow)]`
that uses these newtypes. Since sqlx maps SQLite INTEGER to Rust i64, we need
the Decode/Encode impls for the wrapper types.

### Step 1.4 — Update all call sites

Every function signature, call site, test, and handler that passes an `i64` ID
must be updated to use the newtype. This is the largest mechanical change.

**Key areas:**
- Repository functions: `fn find_by_id(pool, id: i64)` → `fn find_by_id(pool, id: ItemId)`
- Handlers: `Path(id): Path<i64>` stays as `i64` (axum deserialization), but wrap before
  passing to services: `ItemId(id)`
- Scanner: internal use of IDs in loops and comparisons
- Tests: all test setup that creates IDs

**Verification gate:** `cargo test --workspace && bash scripts/verify.sh`

---

## Phase 2: Service Layer (ADR-021, ADR-022, ADR-027)

Create application services that own one business capability each. Handlers
delegate to exactly one service. Services coordinate repositories.

### Step 2.1 — Create `crates/core/src/services/mod.rs`

New directory. Module skeleton:

```
crates/core/src/services/
├── mod.rs            — re-exports all services
├── library.rs        — LibraryService
├── browse.rs         — BrowseService (item listing + enrichment)
├── search.rs         — SearchService
└── genre.rs          — GenreService
```

Each service struct holds `SqlitePool`:

```rust
pub struct BrowseService {
    pool: SqlitePool,
}
```

### Step 2.2 — Extract `BrowseService` (replaces duplicated batch-enrichment)

Create `crates/core/src/services/browse.rs`.

This service encapsulates the 4x-duplicated pattern from handlers:

```rust
impl BrowseService {
    pub fn new(pool: SqlitePool) -> Self { ... }

    /// List items in a library with full enrichment (metadata, genres, cast, crew).
    pub async fn list_library_items(
        &self,
        library_id: LibraryId,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> { ... }

    /// List items by genre with full enrichment.
    pub async fn list_genre_items(
        &self,
        genre_id: GenreId,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> { ... }

    /// List items by person with full enrichment.
    pub async fn list_person_items(
        &self,
        person_id: PersonId,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> { ... }
}
```

`PaginatedItemsResult` is a domain result type (NOT a DTO — that stays in API):

```rust
pub struct PaginatedItemsResult {
    pub items: Vec<EnrichedItem>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

pub struct EnrichedItem {
    pub item: MediaItem,
    pub metadata: Option<EffectiveMetadata>,
    pub genres: Vec<Genre>,
    pub cast: Vec<CastWithPerson>,
    pub crew: Vec<CrewWithPerson>,
}
```

### Step 2.3 — Extract `LibraryService`

Create `crates/core/src/services/library.rs`:

```rust
impl LibraryService {
    pub async fn list_all(&self) -> Result<Vec<LibraryWithCount>, ServiceError> { ... }
    pub async fn get_by_id(&self, id: LibraryId) -> Result<LibraryWithCount, ServiceError> { ... }
}

pub struct LibraryWithCount {
    pub library: Library,
    pub item_count: i64,
}
```

### Step 2.4 — Extract `SearchService`

Create `crates/core/src/services/search.rs`:

```rust
impl SearchService {
    pub async fn search(
        &self,
        query: &str,
        media_type: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> { ... }
}
```

### Step 2.5 — Extract `GenreService`

Create `crates/core/src/services/genre.rs`:

```rust
impl GenreService {
    pub async fn list_all(&self) -> Result<Vec<GenreWithCount>, ServiceError> { ... }
    pub async fn get_by_id(&self, id: GenreId) -> Result<GenreWithCount, ServiceError> { ... }
}
```

### Step 2.6 — Create `ServiceError` type

Create `crates/core/src/services/error.rs`:

```rust
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error(transparent)]
    Repository(#[from] ModelError),
    #[error("{0} not found: {1}")]
    NotFound(&'static str, String),
}
```

### Step 2.7 — Update `AppState` to hold services

**File:** `crates/api/src/lib.rs` (or wherever AppState is defined)

```rust
pub struct AppState {
    pub library_service: LibraryService,
    pub browse_service: BrowseService,
    pub search_service: SearchService,
    pub genre_service: GenreService,
}
```

Each service holds its own `SqlitePool` clone. Implement `FromRef<AppState>` for
each service so handlers can extract them individually.

### Step 2.8 — Rewrite handlers to use services

**Handlers to rewrite (5 handlers across 4 files):**

| Handler | Current state | After |
|---|---|---|
| `libraries::list_libraries` | Calls `library::find_all` + `media_item::counts_by_library_ids` | Calls `library_service.list_all()` |
| `libraries::get_library` | Calls `library::find_by_id` + `media_item::count_by_library_id` | Calls `library_service.get_by_id(id)` |
| `libraries::get_library_items` | Coordinates 6 repos directly | Calls `browse_service.list_library_items(library_id, offset, limit)` |
| `search::global_search` | Coordinates 5 repos directly | Calls `search_service.search(query, type, offset, limit)` |
| `genres::list_genres` | Calls `genre::find_all` + `count_items_by_genres_batch` | Calls `genre_service.list_all()` |
| `genres::get_genre` | Calls `genre::find_by_id` + `count_items_by_genre` | Calls `genre_service.get_by_id(id)` |
| `genres::get_genre_items` | Coordinates 4 repos | Calls `browse_service.list_genre_items(genre_id, offset, limit)` |
| `people::list_people` | Calls `person::find_all` + `count_credits_by_people_batch` | This can stay as-is (it's a simple query) or get a `PersonService` |
| `people::get_person` | Calls `person::find_by_id` + `count_credits_by_person` | Stay or `PersonService` |
| `people::get_person_credits` | Coordinates 4 repos | Calls `browse_service.list_person_items(person_id, offset, limit)` |
| `items::get_item` | Calls `media_item::find_by_id` + `item_with_metadata` | Calls `browse_service.get_item(id)` |

The **principle** after this step: every handler performs exactly one service call
(or a trivial two-call sequence), converts the result to DTOs, and returns.

### Step 2.9 — Update DTOs to take service result types

**File:** `crates/api/src/routes/dto.rs`

`PaginatedItemsResponse::from_items` should accept `PaginatedItemsResult`
instead of `PaginatedItemsParams`. Delete `PaginatedItemsParams`.

**Verification gate:** `cargo test --workspace && bash scripts/verify.sh`

---

## Phase 3: Module Encapsulation (ADR-023)

### Step 3.1 — Restructure `models/` to hide implementation details

Each model module currently exposes every function publicly. Restructure
to a facade pattern:

**Before (`models/collection.rs`):**
```rust
pub async fn insert(...) { ... }
pub async fn find_by_id(...) { ... }
pub async fn update_name(...) { ... }
pub async fn delete(...) { ... }
pub async fn add_item(...) { ... }
pub async fn remove_item(...) { ... }
// ... 6 more public functions
```

**After — split into public model + private repo:**
```
models/
├── mod.rs               — re-exports Collection, CollectionId, CollectionItem
├── collection/
│   ├── mod.rs           — pub use model::*; pub(crate) use repo::*;
│   ├── model.rs         — pub struct Collection { ... } (data types only)
│   └── repo.rs          — pub(crate) async fn insert(...) { ... } (DB access)
```

Same pattern for `media_item`, `user`, `genre`, `person`, etc.

Services import `mariner_core::models::collection::repo` (crate-visible).
External users only see `mariner_core::models::Collection`.

**Alternative (lighter weight):** Instead of subdirectory restructuring, just
change function visibility from `pub` to `pub(crate)` in each model file.
Services (in `core`) can access them; API crate cannot import repos directly.
This is lower-effort and achieves the same encapsulation goal.

### Step 3.2 — Restructure `scanner/` to match the pattern

**File:** `crates/core/src/scanner.rs`

Scanner is already a single file. Move to:
```
scanner/
├── mod.rs      — pub use scanner::scan_library + ScanReport + ScanLibraryParams
└── scanner.rs  — all logic (existing file, renamed)
```

**Verification gate:** `cargo test --workspace && bash scripts/verify.sh`

---

## Phase 4: Constructors & Builders (ADR-026)

### Step 4.1 — Add builder for `MediaMetadata`

**File:** `crates/core/src/models/media_metadata/model.rs`

`MediaMetadata` has 10+ fields, most optional. Replace manual construction with:

```rust
impl MediaMetadata {
    pub fn builder() -> MediaMetadataBuilder { MediaMetadataBuilder::default() }
}

pub struct MediaMetadataBuilder { ... }
impl MediaMetadataBuilder {
    pub fn media_item_id(mut self, id: ItemId) -> Self { ... }
    pub fn title(mut self, title: impl Into<String>) -> Self { ... }
    pub fn year(mut self, year: Option<i64>) -> Self { ... }
    // ...
    pub fn build(self) -> MediaMetadata { ... }
}
```

Update all call sites that construct `MediaMetadata` manually.

### Step 4.2 — Add builders for other multi-field types

Same pattern for: `EffectiveMetadata`, `NewMediaItem`, `NewMediaMetadata`,
`NewCollection`.

### Step 4.3 — Audit all public `pub` fields for invariants

Any struct with `pub` fields that can be set to invalid states should have
those fields made private with accessor methods or validation in the
constructor. Walk through `models/` and `scanner`.

**Verification gate:** `cargo test --workspace && bash scripts/verify.sh`

### Phase 4 — delivered (2026-07-31)

All three steps landed in one commit. Design decisions, as applied:

**Step 4.1 — `MediaMetadata::builder()`.** `MediaMetadata` is a DB row snapshot
produced by `sqlx::FromRow`; there were zero manual construction sites. The
builder is therefore the canonical ADR-026 construction path (used by
tests; rows themselves keep coming from SQL). Fields stay `pub` — it is a
read model; the DB is the invariant enforcer at this boundary.

**Step 4.2 — builders for `NewMediaItem`, `NewMediaMetadata`, `NewCollection`,
`EffectiveMetadata`.** The three `New*` input types got **private fields** +
`pub(crate)` accessors (repo layers bind through them) + a builder whose
`build()` requires every non-optional field. `EffectiveMetadata` is a computed
read model consumed by the API crate, so its fields stay `pub`; its builder is
now the single construction path and `build_effective` uses it in both
branches.

All ~80 construction sites were converted (production: scanner insert path +
`build_effective`; tests: every struct literal). A one-off conversion script
was used for the mechanical test-site rewrites and deleted afterwards.

**Step 4.3 — pub-field audit.**

- **Made private (invalid states were constructible):** `NewMediaItem`
  (empty `path`), `NewMediaMetadata` (empty `title`), `NewCollection`
  (empty `name`). `build()` returns `Result` and rejects missing required
  fields + empty strings.
- **Kept `pub` — DB row snapshots** (`MediaItem`, `Collection`,
  `MetadataOverride`, …): only constructible by `sqlx::FromRow` from real
  rows; no app-side construction path exists.
- **Kept `pub` — `EffectiveMetadata`:** read model; consumers (API DTOs)
  read fields directly.
- **No action (already validated or plumbing):** `NewMetadataOverride`
  (validated by `validate_field_name`/`validate_override_value` at the
  `apply_override` boundary), `NewCollectionItem`/`NewMediaItemGenre`/
  `NewMediaItemCast`/`NewMediaItemCrew` (small join-row inputs),
  `UpdateMediaMetadata` (update-path input; not in builder scope),
  `*Params` structs (internal repo plumbing).

**Supporting changes:** `ModelError::InvalidModel(&'static str)` added and
mapped to 422 in `crates/api/src/error.rs`; the scanner maps builder errors to
`ScanError` (unreachable in practice — the walker never yields an empty path);
`collection::insert` now binds its own `updated_at` instead of reusing
`created_at` (latent inconsistency fixed while adding accessors).

---

## Phase 5: Domain Events (ADR-025)

### Step 5.1 — Define the event trait and bus

Create `crates/core/src/events.rs`:

```rust
/// A domain event — something that already happened.
pub trait DomainEvent: Send + Sync + 'static {
    fn event_name(&self) -> &'static str;
}

/// In-process event bus. Subscribers register for specific event types.
pub struct EventBus {
    subscribers: Vec<Box<dyn EventSubscriber>>,
}

impl EventBus {
    pub fn new() -> Self { ... }
    pub fn subscribe(&mut self, subscriber: Box<dyn EventSubscriber>) { ... }
    pub async fn publish(&self, event: &dyn DomainEvent) { ... }
}
```

### Step 5.2 — Define first events

```rust
pub struct LibraryScanned {
    pub library_id: LibraryId,
    pub report: ScanReport,
}

pub struct ItemMetadataUpdated {
    pub item_id: ItemId,
    pub provider: String,
}
```

### Step 5.3 — Wire events into the scanner

**File:** `crates/core/src/scanner/scanner.rs`

After `scan_library` completes, publish `LibraryScanned` event via the bus.
The scanner takes `&EventBus` as a dependency.

### Step 5.4 — Wire the event bus into AppState

**File:** `crates/api/src/lib.rs`

Add `EventBus` to `AppState`. Subscribers are registered at startup.

### Step 5.5 — Register a logging subscriber (first consumer)

A trivial subscriber that logs events. This proves the plumbing works without
adding real side effects (search indexing, WebSocket notifications, etc.
come later).

**Verification gate:** `cargo test --workspace && bash scripts/verify.sh`

### Phase 5 — delivered (2026-07-31)

All five steps landed in one commit. Design decisions, as applied:

**Step 5.1 — event trait and bus** (`crates/core/src/events.rs`, exported from
`mariner_core`). `DomainEvent` requires `Any + Debug + Send + Sync + 'static`
and provides `event_name()` (stable `&'static str` used by subscribers to
filter) and `as_any()` (downcast for subscribers that need the concrete type).
`EventSubscriber` uses `#[async_trait]` (core already depends on it for the
metadata providers) so `handle` futures are `Send`. `EventBus` stores
subscribers as `Arc<dyn EventSubscriber>` — not the plan sketch's `Box` — so
the bus is `Clone` (required because `AppState` derives `Clone` for Axum).
Subscribers run sequentially in registration order; a failing subscriber is
responsible for containing its own error.

**Step 5.2 — first events.** `LibraryScanned { library_id, report }` and
`ItemMetadataUpdated { item_id, provider }`, each with a public
`EVENT_NAME` const. Only `LibraryScanned` is wired; `ItemMetadataUpdated` is
defined for the enrichment pipeline (MAR-024) and nothing publishes it yet.

**Step 5.3 — scanner wiring** (`crates/core/src/scanner/service.rs`). The plan
said the scanner takes `&EventBus`; applied as **constructor injection**
instead of a per-call parameter: `ScannerService` owns an `EventBus`,
`new(pool)` starts with an empty bus, `with_event_bus(pool, bus)` shares one.
This keeps every existing call site (bench + ~25 tests) unchanged while still
making the bus a real dependency. `scan_library` publishes `LibraryScanned`
once the scan completes (success only).

**Step 5.4 — bus in `AppState`** (`crates/api/src/lib.rs`): `AppState` gained
an `events: EventBus` field, populated by `AppState::new`.

**Step 5.5 — logging subscriber** (`crates/api/src/events.rs`):
`LoggingSubscriber` logs every event at info level with `tracing`. Registered
inside `AppState::new`, so the mariner binary picks it up with no extra wiring.
`async-trait` was added to the api crate's dependencies.

Tests: 5 bus/event unit tests in `events.rs`, a scanner test proving a real
scan publishes `LibraryScanned` with the correct library id + report, and an
api test asserting `AppState::new` registers the subscriber.

**All phases 0–5 complete — ADRs 020–027 fully implemented.** Remaining gap:
`ItemMetadataUpdated` is published by no one until MAR-024 lands.

---

## Dependency Graph

```
Phase 0 (ADR-020 fix)
  │
  ▼
Phase 1 (ADR-024: domain types)
  │
  ▼
Phase 2 (ADR-021/022/027: services)
  │
  ├──── Phase 3 (ADR-023: encapsulation) ──── can parallelize with Phase 4
  │
  ├──── Phase 4 (ADR-026: constructors)  ──── can parallelize with Phase 3
  │
  ▼
Phase 5 (ADR-025: events)
```

Phases 0 → 1 → 2 are strictly sequential. Phases 3 and 4 can run in parallel
after Phase 2. Phase 5 depends on Phase 2 (needs services to exist).

---

## Verification Checklist

After **every** step, run:
```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash scripts/verify.sh
```

After **every phase**, additionally run:
```bash
cargo build --workspace --release  # catch dead code / unused imports
bash scripts/critic.sh
```

---

## Effort Estimates

| Phase | Steps | Complexity | Touch points |
|---|---|---|---|
| 0 (ADR-020 fix) | 3 | Low | ~6 files |
| 1 (domain types) | 4 | **High** | ~20 files, sqlx type impls |
| 2 (services) | 9 | **High** | ~10 new files, ~8 existing handlers |
| 3 (encapsulation) | 2 | Medium | ~15 model files (visibility changes) |
| 4 (constructors) | 3 | Low | ~5 files (builder additions) |
| 5 (events) | 5 | Medium | ~3 new files, scanner + app wiring |

Phase 2 is the largest single change — it creates the service layer and
rewrites every handler. Phase 1 is the most mechanical but touches the most
files due to the newtype migration.
