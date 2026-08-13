---
name: writer-actor-entity-migration
description: "Migrates a single repository entity from direct SqlitePool writes to the WriteActor pattern. Accepts a repo path (e.g., crates/core/src/models/favorite/repo.rs), analyzes the entity for complexity and dependencies, reports a migration plan with effort estimates, asks for permission, then executes bottom-up: repo → service → API routes. Use when the user asks to migrate an entity to the WriteActor, to wire a service through the single-writer architecture, or to apply the write-actor plan to a specific repo."
---

# Writer-Actor Entity Migration

You migrate one entity at a time from the old pattern (repo writes directly to
`SqlitePool`) to the new pattern (repo writes go through `WriteActorHandle`).
The service still calls the repo — the repo's implementation changes, not the
service's call sites. **The repo is the only layer that touches the database,**
per ADR-014. You work bottom-up: repo first, then service, then API routes,
then tests. You never change more than one entity per invocation unless a
hard dependency forces it.

---

## Mandatory pre-read: ADRs and plan

**Before Phase 0, you MUST read these sections from `.agents/decisions.md` and
`docs/plans/write-actor.md`.** Do not skim — read them line by line. They
define constraints that every migration must follow without exception.

### From `.agents/decisions.md`:

| ADR | Title | Why it matters for this migration |
|---|---|---|
| **ADR-014** | Repository pattern on top of sqlx | ALL DB access goes through the repo. The service calls repo functions; it never writes SQL or reaches into the actor directly. |
| **ADR-013** | Testing is mandatory (§ Test data factories) | `seed_*` factories in `test_support.rs` are the canonical way to create test data. After migration, every test uses `test_db()` (not `test_pool()`). `test_db()` returns a `TestDb` with `pool`, `handle`, and a `TempDir` guard — one call gives you everything. |
| **ADR-018** | Cross-crate test infrastructure via `test-utils` | `test_db()`, `TestDb`, and test-only helpers are gated behind `#[cfg(any(test, feature = "test-utils"))]`. |
| **ADR-021** | Dependency direction | `core` must not depend on HTTP/Axum/DTOs. The WriteActor lives in `core`; the handle is passed down from the binary crate. |
| **ADR-022** | Business logic belongs in services | Services orchestrate repos. Repos persist and retrieve data. Repos never contain business decisions. The migration must not move business logic into the repo. |
| **ADR-027** | Services own one business capability | One service per business capability. The migration doesn't change which service calls which repo. |

### From `docs/plans/write-actor.md`:

Read the **Target end-state** (§2, especially the architecture diagram and D1-D7) and
the **"What does NOT change"** section (§10). The key invariants:

- Writes go through the actor; reads stay on `SqlitePool` (WAL mode, concurrent).
- Priority lanes: `send_high()` for user actions, `send_low()` for background work.
- Multi-write atomicity uses a single `WriteCommand` variant, not multiple generic commands.
- `activity_feed` stays on its own SQLite file and does NOT go through the WriteActor.
- **Tests use `test_db()`** (file-backed pool + spawned WriteActor on same DB) — the
  canonical actor-aware test setup. Returns `TestDb { pool, handle, _dir }`. Never use
  `test_pool()` (in-memory, actor-unaware) for tests that exercise writes after migration.
  Never use `test_pool_with_actor()` — `test_db()` replaces it.

---

## Phase 0 — Understand the entity

Given the repo path (e.g. `crates/core/src/models/favorite/repo.rs`):

1. **Read the repo file.** List every public write function:
   `INSERT`, `UPDATE`, `DELETE`, `UPSERT`, anything that calls `.execute()`
   on a pool/connection and is NOT purely SELECT. Note each function's
   table(s), parameters, and return type.

2. **Read the model file** (`model.rs` in the same directory). Note the
   struct name, its table name (usually obvious from the struct — if not,
   check the repo queries), and which columns are written.

3. **Find the service.** The mapping from repo dir to service file is:
   - `models/favorite/` → `services/favorite.rs` → `FavoriteService`
   - `models/playback_state/` → `services/playback.rs` → `PlaybackService`
   - `models/session/` → `services/auth.rs` → `AuthService` (or session helpers)
   - `models/collection/` → `services/collection.rs` → `CollectionService`
   - `models/library/` → `services/library.rs` → `LibraryService`
   - `models/user/` → `services/user.rs` / `services/auth.rs` → `UserService` / `AuthService`
   - `models/download/` → `services/download.rs` → `DownloadService`
   - `models/media_item/` → `services/browse.rs` + scanner + enrichment (complex — see below)
   - `models/webhook_config/` → `services/webhook.rs` → `WebhookService`
   - `models/metadata_override/` → `services/overrides.rs` → `OverrideService`
   - `models/genre/`, `models/person/`, `models/artist/`, `models/album/`, `models/tv_show/`, `models/tv_season/` — these are written ONLY during enrichment or scan, which already use specific `WriteCommand` variants. They are NOT independently migrated.

   If no service file exists for this entity, or the service only reads, report
   that and stop — no migration is needed.

4. **Read the service file** (skimming is fine — you need to see the struct
   and which repo functions it calls). Note:
   - Does the struct already have a `write_actor: WriteActorHandle` field?
   - Does the constructor accept `WriteActorHandle`?
   - Which repo write functions does it call?

---

## Phase 1 — Classify the entity

### Simple (single-table CRUD)

The entity writes to exactly ONE table, one row at a time. Examples:

| Entity | Table | Write ops |
|---|---|---|
| `favorite` | `user_favorites` | `add` (INSERT OR IGNORE), `remove` (DELETE) |
| `playback_state` | `playback_state` | `upsert` (ON CONFLICT DO UPDATE) |
| `session` | `sessions` | `insert`, `delete` |
| `user` | `users` | `insert`, `update` |
| `collection` | `collections` + `collection_items` | Note: two tables but simple — use two generic commands |
| `download` | `downloads` | `insert`, `update`, `delete` |
| `library` | `libraries` | `insert`, `update`, `delete` |
| `webhook_config` | `webhook_configs` | `insert`, `delete` |
| `metadata_override` | `metadata_overrides` | `apply_override` (upsert), `clear_override` (delete) |

For simple entities: **rewrite the repo's write functions** to use the
WriteActor's generic commands internally. The repo keeps its typed function
signature (parameters, return types) — only the implementation changes from
`sqlx::query!` to actor calls. The service calls the repo function as before
and does not know whether the write is direct or actor-backed.

### Complex (multi-table atomic)

The entity spans multiple tables that must commit together, OR it's part of
enrichment/scan which already has a specific `WriteCommand` variant:

| Entity | Existing WriteCommand variant |
|---|---|
| `media_item` (scan batch) | `InsertBatch`, `UpdateSizeMtimeBatch`, `ClearMissingBatch`, `MarkMissingBatch` |
| `media_metadata` + linked tables (enrichment) | `EnrichItem`, `EnrichShow` |
| `technical_info` + tracks (probe) | `ProbeItem` |

These are already handled — the WriteActor has dedicated command handlers for
them. **Do not migrate these with generic commands.** Instead, check whether
the service is ALREADY sending the specific `WriteCommand` variant through the
handle, or still writing directly. If it's still direct, you need to replace
the direct write path with the specific command.

### Read-only

If every function in the repo is a SELECT (no INSERT/UPDATE/DELETE/UPSERT),
report that and stop. Reads stay on `SqlitePool` forever. Examples:
`genre::list_*`, `person::list_*`, `browse::*`, `music::list_*`, `show::list_*`.

---

## Phase 2 — Dependency check

Before migrating, answer:

1. **Does this entity's write depend on another entity that hasn't been migrated yet?**
   - Example: `collection_items` inserts depend on `collections` existing, but
     both are in the same repo — you migrate them together.
   - Example: `media_metadata` writes happen inside enrichment which already
     has `WriteCommand::EnrichItem` — no dependency issue.
   - Most simple entities have NO cross-entity write dependency. They write to
     their own table and the FK targets already exist at write time.

2. **Is the service constructed inside `AppState::new()`?**
   - If YES: use the **builder pattern** (see Step 2). Do NOT change
     `AppState::new`'s signature — that forces every test call site across
     dozens of route files to change. Instead, leave `AppState::new(pool, expiry)`
     as-is and inject the handle via a builder after construction in `main.rs`.
   - If NO (service only constructed directly in `main.rs`): add the handle to
     `new()` directly.

3. **Does anything outside the repo+service directly call the repo's write
   functions?**
   - Check `test_support.rs` for `seed_*` factories that call the repo
     directly. These need updating to pass the handle.
   - Check for direct repo calls in scanner/enrichment/probe code.

4. **Are there API routes that call this service (in `crates/api/`)?**
   - Check `crates/api/src/routes/` for handlers that construct or call the
     service. If the handler just extracts via `State<MyService>`, no change
     is needed — the service already carries the handle internally.

---

## Phase 3 — Report findings

Before touching any code, present a compact report:

```
## Migration report for: <repo_path>

**Entity:** <ModelName> → `<table_name>`
**Classification:** Simple | Complex | Read-only
**Service:** <service_path> → `<ServiceName>`
**API routes:** <list of route files, or "none — no handler constructs this service">

**Dependencies:** None | Must migrate <other_entity> first | Co-migrate <other>
**Touched files:** N (list them)
**Estimated LoC changed:** ~N (additions + deletions)
**Test impact:** <"seed_* factories need handle" | "N tests need updating">
```

Then ask: "Proceed with this migration?" Wait for the user's explicit yes.

---

## Phase 4 — Execute the migration (bottom-up)

When the user says yes, execute in this order. Never skip a step.

**The cardinal rule** (ADR-014): every DB interaction goes through the repo.
The service calls `my_entity::insert(&self.write_actor, &config)` — the repo
function owns the SQL, the column names, the `SqlValue` construction, and the
`TableName`. The service never constructs `SqlValue`s or `TableName`s directly.

### Step 1: The repo module (rewrite write functions)

For **simple** entities:

1. Read the repo's write functions one more time — note the exact SQL,
   columns, bind values, and which ones are idempotent (`INSERT OR IGNORE`,
   `ON CONFLICT`).

2. **Verify the `TableName` mapping.** Open `crates/core/src/write_actor.rs`,
   find the entity's variant in `enum TableName`, and check `as_str()` matches
   the actual table name from the migration SQL. **The `as_str()` mapping may
   have a pre-existing bug** — it was never exercised before this migration.
   Fix any mismatch before proceeding.

3. **Rewrite each write function** to take `&WriteActorHandle` instead of
   `impl sqlx::Executor`, and use the actor's generic commands internally.
   The function keeps its typed signature (parameters, return type, error
   type) — only the implementation body changes.

   **Before:**
   ```rust
   pub async fn insert(
       executor: impl sqlx::Executor<'_, Database = Sqlite>,
       config: &NewWebhookConfig,
   ) -> Result<WebhookConfig, ModelError> {
       sqlx::query_as::<_, WebhookConfig>(
           "INSERT INTO webhook_configs (id, url, event_types, created_by, created_at, enabled)
            VALUES (?1, ?2, ?3, ?4, ?5, 1)
            RETURNING ...",
       )
       .bind(&config.id)
       // ... more binds ...
       .fetch_one(executor)
       .await
       .map_err(|e| ModelError::DatabaseError(e.to_string()))
   }
   ```

   **After:**
   ```rust
   use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
   use tokio::sync::oneshot;

   pub async fn insert(
       write_actor: &WriteActorHandle,
       config: &NewWebhookConfig,
   ) -> Result<WebhookConfig, ModelError> {
       let (tx, rx) = oneshot::channel();
       write_actor
           .send_high(WriteCommand::GenericInsert {
               table: TableName::WebhookConfigs,
               columns: vec!["id", "url", "event_types", "created_by", "created_at", "enabled"],
               values: vec![
                   SqlValue::text(config.id.to_string()),
                   SqlValue::text(&config.url),
                   SqlValue::text(&config.event_types),
                   SqlValue::text(config.created_by.to_string()),
                   SqlValue::integer(config.created_at),
                   SqlValue::integer(1),
               ],
               reply: tx,
           })
           .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
       // Two chained ? operators: first unwraps RecvError (actor stopped),
       // second unwraps WriteError (sqlx error from the actor's handler).
       rx.await
           .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
           .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
       // Construct return value from the known inputs — the actor returns u64
       // (rows affected), not the inserted entity.
       Ok(WebhookConfig {
           id: config.id.clone(),
           url: config.url.clone(),
           event_types: config.event_types.clone(),
           created_by: config.created_by.clone(),
           created_at: config.created_at,
           enabled: true,
       })
   }
   ```

   **Mapping repo SQL patterns to actor methods:**

   | Repo SQL pattern | Actor method |
   |---|---|
   | `INSERT INTO t (cols) VALUES (vals)` | `handle.insert(table, columns, values)` |
   | `INSERT OR IGNORE INTO t ...` | `handle.insert(table, columns, values)` (idempotent — caught by UNIQUE constraint) |
   | `UPDATE t SET ... WHERE ...` | `handle.update(table, set_cols, set_vals, filter_cols, filter_vals)` |
   | `DELETE FROM t WHERE ...` | `handle.delete(table, filter_cols, filter_vals)` |
   | `INSERT ... ON CONFLICT DO UPDATE` | `handle.upsert(table, cols, vals, conflict_cols, update_cols)` |

4. **Return values:** The actor's generic commands return `u64` (rows affected),
   not the inserted/updated entity. If the caller (service) needs the entity
   back, the repo function must construct it from the input parameters.
   - If all fields are known from the input (common for inserts where `id` and
     `created_at` are generated inside the function), construct and return the
     entity.
   - If the caller depends on a database-generated value that the input doesn't
     have (rare — we use UUIDs, not autoincrement), report this as a blocker in
     Phase 3.

5. **Priority:** Use `send_high()` for user-initiated writes (toggling a
   favorite, updating playback position). Use `send_low()` for background
   writes (enrichment, probe, scan). The convenience methods (`insert`,
   `update`, `delete`, `upsert`) use `send_low()` by default — for user
   actions, construct the `WriteCommand::GenericInsert { ... }` manually and
   send through `send_high()`.

   Add `use crate::write_actor::WriteCommand;` and `use tokio::sync::oneshot;`
   when sending through `send_high()`.

6. **Error handling for oneshot channels:** The pattern is:
   ```rust
   rx.await
       .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
       .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
   ```
   The first `?` unwraps `RecvError` (actor stopped / channel closed). The
   second `?` unwraps `WriteError` (sqlx error from the actor's handler).
   Do NOT use `??` — it doesn't chain cleanly across the two error types.

For **complex** entities: skip the repo step entirely — these already have
specific `WriteCommand` handlers in `write_actor.rs`. Move to Step 2.

### Step 2: The service (pass the handle to the repo)

The service does NOT construct `SqlValue`s or `TableName`s. It only gains a
`write_actor` field and passes it to the repo functions.

**CRITICAL — choose the right injection strategy:**

**If the service is constructed inside `AppState::new()`:** use the **builder
pattern**. Do NOT change `AppState::new`'s signature — that forces every test
call site across dozens of route files to change. Instead, leave
`AppState::new(pool, expiry)` as-is and inject the handle via a builder method
after construction in `main.rs`.

```rust
// In the service — use Option<WriteActorHandle>.
pub struct MyService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    // ... other fields ...
}

impl MyService {
    /// Create without a handle — must call with_write_actor() before writes.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool, write_actor: None, /* ... */ }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    // In write methods:
    // self.write_actor.as_ref().expect("write_actor not set — call with_write_actor()")
}

// In AppState::new — unchanged from original:
webhook_service: WebhookService::new(pool.clone()),

// In main.rs — inject after AppState construction:
let mut state = AppState::new(pool.clone(), Some(expiry));
state.webhook_service = state
    .webhook_service
    .with_write_actor(write_actor_handle.clone());
```

**If the service is NOT constructed inside `AppState::new()`** (only exists as
a standalone in `main.rs`): add the handle to `new()` directly.

```rust
pub fn new(pool: SqlitePool, write_actor: WriteActorHandle) -> Self {
    Self { pool, write_actor, /* ... */ }
}

// In write methods: &self.write_actor
```

General steps:

1. Add `use crate::write_actor::WriteActorHandle;` to the service imports.

2. Update each write call site to pass `&self.write_actor` instead of
   `&self.pool`:
   - **Before:** `my_entity::insert(&self.pool, &config).await?;`
   - **After:**  `my_entity::insert(&self.write_actor, &config).await?;`
   (With the builder pattern: `self.write_actor.as_ref().expect(...)`)

3. Keep `pool` on the struct for read calls:
   - `my_entity::find_all(&self.pool).await?` stays unchanged.

4. **Error mapping:** The repo function already returns `ModelError`. The
   service's `?` and `#[from]` on the service error type handle conversion
   automatically — no new `.map_err(...)` needed at the service boundary.

### Step 3: test_support.rs (seed factories)

The `seed_*` factory in `crates/core/src/test_support.rs` calls the repo's
write function directly. Update it to accept `&WriteActorHandle` alongside
`&SqlitePool`. The pool parameter is still needed because other seed functions
(like `seed_user`) read from the pool. If the factory only writes (no queries),
prefix the pool with `_`.

```rust
// After migration — factory takes both handle and pool:
pub async fn seed_webhook_config(
    handle: &WriteActorHandle,
    pool: &SqlitePool,  // or _pool if unused
    url: &str,
    event_filter: &[&str],
    created_by: &UserId,
) -> WebhookConfig {
    let now = now_secs();
    webhook_config::insert(handle, &NewWebhookConfig::from_event_types(/* ... */))
        .await
        .expect("seed_webhook_config: insert must succeed")
}
```

Test callers use `test_db()` which gives both pool and handle:
```rust
let db = test_support::test_db().await;
let config = test_support::seed_webhook_config(&db.handle, &db.pool, "https://...", &["evt"], &user.id).await;
```

### Step 4: Callers (main.rs)

1. Check `crates/mariner/src/main.rs` for the service construction site.
   The handle is available as `write_actor_handle` in `main()`.

2. **If using the builder pattern** (service in `AppState::new`):
   ```rust
   // Before:
   let webhook_service = WebhookService::new(pool.clone());
   // After:
   let webhook_service = WebhookService::new(pool.clone())
       .with_write_actor(write_actor_handle.clone());

   // For the AppState copy, inject after construction:
   let mut state = AppState::new(pool.clone(), Some(expiry));
   state.webhook_service = state
       .webhook_service
       .with_write_actor(write_actor_handle.clone());
   ```

3. **If NOT using the builder** (service only in main.rs):
   - **Before:** `MyService::new(pool.clone())`
   - **After:**  `MyService::new(pool.clone(), write_actor_handle.clone())`

### Step 5: API routes

1. Check `crates/api/src/routes/` for handlers that call this service.

2. If the handler extracts the service via `State<MyService>`, no change is
   needed — the service already carries the handle internally (either via
   the builder or direct injection).

3. If the handler constructs the service directly (not via `AppState`), it
   needs access to the `WriteActorHandle`. The handle should come from
   `AppState` (add it there if not already present).

### Step 6: Verify

1. Run `cargo check` on the affected crates to verify compilation.

2. **Migrate tests to `test_db()`:** Every test that constructs the migrated
   service must use `test_support::test_db().await` instead of
   `test_support::test_pool().await`. `test_db()` is file-backed, actor-aware,
   and gives you `TestDb { pool, handle, _dir }` in one call.
   - Tests that only exercise read paths (no writes) may continue using
     `test_pool()` during transitional periods, but prefer `test_db()` for
     consistency.

3. **Route-level tests with helper functions — TestDb lifetime:** If a test
   helper function (like `test_state_with_admin()`) calls `test_db()` and
   constructs the AppState, the `TestDb` MUST be returned to the caller.
   Otherwise `_dir` (the `TempDir`) is dropped when the helper returns,
   deleting the database file — and all subsequent writes fail with
   `no such table`.

   **Correct pattern:**
   ```rust
   // Helper returns TestDb so the temp dir stays alive.
   async fn test_state_with_admin() -> (crate::AppState, String, TestDb) {
       let db = test_support::test_db().await;
       let user = seed_user(&db.pool, "admin", true).await;
       let session = seed_session(&db.pool, &user.id).await;
       let mut state = crate::AppState::new(db.pool.clone(), None);
       state.webhook_service = state
           .webhook_service
           .with_write_actor(db.handle.clone());  // clone, don't move
       (state, session.token, db)  // return db so _dir stays alive
   }

   // Caller destructures with _db to hold the lifetime.
   let (state, token, _db) = test_state_with_admin().await;
   ```

   All callers must update their destructuring to include the extra `_db` field.

4. Run `cargo test --workspace` — all existing tests must pass.

5. Run `bash scripts/verify.sh` to pass the full gate (ADR-032).

6. Run the grep completion check from the write-actor plan (§5) to verify no
   direct write path remains for this entity's table outside the actor.

7. **Audit for leftover `test_pool()` calls** in test files touching the
   migrated entity. Every `test_pool()` that creates a service doing writes
   must become `test_db()`.

---

## Phase 5 — Document

After the migration compiles and tests pass:

1. Update `.agents/tasks.md` — add a checkbox under WriteActor > Pending
   with the entity name, marked `[x]`.

2. If the entity's repo write functions were the LAST remaining direct
   write path for a category, note that in the task list.

3. Update `.agents/context.md` with the current migration state (terse).

---

## Edge cases

### Service is constructed inside `AppState::new()` (common)

The service's `new()` is called inside `AppState::new()`. Changing
`AppState::new`'s signature to accept `WriteActorHandle` forces every test
call site (`AppState::new(pool, None)`) across dozens of route test files to
change. **Use the builder pattern instead** — see Step 2 for the full
approach. The handle is injected via a `with_write_actor()` builder called
in `main.rs` after `AppState` construction.

### Entity needs a custom WriteCommand variant

If the entity writes to multiple tables atomically and no existing
`WriteCommand` variant covers it, you have two choices:

1. **Use multiple generic commands** — if the tables don't need atomicity
   (they're independent within the same service method), send separate
   commands. The actor batches them opportunistically anyway.

2. **Add a new WriteCommand variant** — if true multi-table atomicity is
   required (all-or-nothing), add a variant to `WriteCommand`, a handler
   method on `WriteActor`, and a convenience sender on `WriteActorHandle`.
   Report this as a design decision before proceeding.

### Entity has no service

Some repos are called directly by other repos or by the scanner without a
dedicated service. Examples: `media_metadata` (called by enrichment service),
`genre`/`person`/`artist`/`album` (called by enrichment). These are already
handled by the specific `WriteCommand` variants in the enrichment path.
Report these as "no independent migration needed" and stop.

### Entity's write function returns a database-generated value

The actor's generic commands return `u64` (rows affected). If the service
depends on a value that only the database can produce (e.g. an autoincrement
id, a timestamp generated by a DEFAULT expression), you must either:

1. Generate the value in the repo function before sending to the actor
   (preferred — we use UUIDs everywhere, per ADR-030), or
2. Use a custom command with a typed reply channel.

Report which approach you'll take in Phase 3 before proceeding.

### Pre-existing `TableName::as_str()` bug

The `TableName::as_str()` mapping in `write_actor.rs` may return the wrong
table name — it was never exercised before the first entity migration. In
Phase 0, when you note the table name from the repo SQL, cross-check it
against `TableName::as_str()`. If there's a mismatch (e.g. `"webhook_config"`
vs `"webhook_configs"`), fix the `as_str()` mapping. This is a pre-existing
bug uncovered by the migration, not a migration error.

### Route-level test helpers and TestDb lifetime

If a test helper function creates state from `test_db()` and returns it,
the `TestDb` (specifically its `_dir: TempDir`) must stay alive for the
entire test duration. If the helper drops `TestDb`, the temp directory is
deleted and all subsequent writes fail with `no such table`.

**Always return `TestDb` from helpers that call `test_db()`.** The caller
binds it as `let (state, token, _db) = helper().await;` — the `_db` variable
(underscore-prefixed to suppress unused-variable warnings) keeps the temp
directory alive.

## Quick reference: actor convenience methods

These are called inside the **repo** functions, not the service.

```rust
// Low-priority convenience methods (background work) — call handle.xxx() and await.

// Insert one row.
handle.insert(
    TableName::UserFavorites,
    vec!["id", "user_id", "media_item_id", "created_at"],
    vec![SqlValue::text(id), SqlValue::text(uid), SqlValue::text(iid), SqlValue::integer(now)],
).await?;

// Update rows matching a filter.
handle.update(
    TableName::PlaybackState,
    vec!["position_seconds", "updated_at"],            // SET columns
    vec![SqlValue::real(pos), SqlValue::integer(now)], // SET values
    vec!["user_id", "media_item_id"],                  // WHERE columns
    vec![SqlValue::text(uid), SqlValue::text(iid)],    // WHERE values
).await?;

// Delete rows matching a filter.
handle.delete(
    TableName::UserFavorites,
    vec!["user_id", "media_item_id"],
    vec![SqlValue::text(uid), SqlValue::text(iid)],
).await?;

// Upsert (INSERT ... ON CONFLICT DO UPDATE).
handle.upsert(
    TableName::PlaybackState,
    vec!["id", "user_id", "media_item_id", "position_seconds", "updated_at"],
    vec![SqlValue::text(id), SqlValue::text(uid), SqlValue::text(iid), SqlValue::real(0.0), SqlValue::integer(now)],
    vec!["user_id", "media_item_id"],            // conflict target
    vec!["position_seconds", "updated_at"],      // columns to update on conflict
).await?;

// High-priority send (user actions) — construct the command manually.
// Use this pattern when the write is triggered by a user action.
let (tx, rx) = oneshot::channel();
handle.send_high(WriteCommand::GenericInsert {
    table: TableName::UserFavorites,
    columns: vec!["id", "user_id", "media_item_id", "created_at"],
    values: vec![SqlValue::text(id), SqlValue::text(uid), SqlValue::text(iid), SqlValue::integer(now)],
    reply: tx,
}).map_err(|e| MyModelError::DatabaseError(e.to_string()))?;
// Two chained ? — first unwraps RecvError, second unwraps WriteError.
rx.await
    .map_err(|_| MyModelError::DatabaseError("write actor stopped".to_string()))?
    .map_err(|e| MyModelError::DatabaseError(e.to_string()))?;
```
