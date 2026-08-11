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
| `webhook_config` | `webhook_config` | `insert`, `update`, `delete` |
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

2. **Does the service constructor signature need to change?**
   - The service struct gains a `write_actor: WriteActorHandle` field.
   - `new()` gains a `write_actor: WriteActorHandle` parameter.
   - `main.rs` likely already has `write_actor_handle` — check that the call
     site passes it to the updated constructor.

3. **Does anything outside the repo+service directly call the repo's write
   functions?**
   - Check `test_support.rs` for `seed_*` factories that call the repo
     directly. These need updating to pass the handle (or use a test-only
     path).
   - Check for direct repo calls in scanner/enrichment/probe code.

4. **Are there API routes that call this service (in `crates/api/`)?**
   - Check `crates/api/src/routes/` for handlers that construct or call the
     service. If the service constructor changed, those handlers need the
     `WriteActorHandle` too (which comes from `AppState`).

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

2. **Rewrite each write function** to take `&WriteActorHandle` instead of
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
   use crate::write_actor::{SqlValue, TableName, WriteActorHandle};

   pub async fn insert(
       write_actor: &WriteActorHandle,
       config: &NewWebhookConfig,
   ) -> Result<WebhookConfig, ModelError> {
       write_actor
           .insert(
               TableName::WebhookConfigs,
               vec!["id", "url", "event_types", "created_by", "created_at", "enabled"],
               vec![
                   SqlValue::text(config.id.to_string()),
                   SqlValue::text(&config.url),
                   SqlValue::text(&config.event_types),
                   SqlValue::text(config.created_by.to_string()),
                   SqlValue::integer(config.created_at),
                   SqlValue::integer(1),
               ],
           )
           .await
           .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
       // Construct return value from the known inputs — the actor returns ()
       // so if the caller needs the entity back, build it from the input.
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

3. **Return values:** The actor's generic commands return `u64` (rows affected),
   not the inserted/updated entity. If the caller (service) needs the entity
   back, the repo function must construct it from the input parameters.
   - If all fields are known from the input (common for inserts where `id` and
     `created_at` are generated inside the function), construct and return the
     entity.
   - If the caller depends on a database-generated value that the input doesn't
     have (rare — we use UUIDs, not autoincrement), report this as a blocker in
     Phase 3.

4. **Priority:** Use `send_high()` for user-initiated writes (toggling a
   favorite, updating playback position). Use `send_low()` for background
   writes (enrichment, probe, scan). The convenience methods (`insert`,
   `update`, `delete`, `upsert`) use `send_low()` by default — for user
   actions, construct the `WriteCommand::GenericInsert { ... }` manually and
   send through `send_high()`.

   Add a `use crate::write_actor::WriteCommand;` import when sending through
   `send_high()`.

For **complex** entities: skip the repo step entirely — these already have
specific `WriteCommand` handlers in `write_actor.rs`. Move to Step 2.

### Step 2: The service (pass the handle to the repo)

The service does NOT construct `SqlValue`s or `TableName`s. It only gains a
`write_actor` field and passes it to the repo functions.

1. Add `use crate::write_actor::WriteActorHandle;` to the service imports.

2. Add `write_actor: WriteActorHandle` to the service struct.

3. Update `new()` to accept `WriteActorHandle` and store it.

4. Update each write call site to pass `&self.write_actor` instead of
   `&self.pool`:

   - **Before:** `my_entity::insert(&self.pool, &config).await?;`
   - **After:**  `my_entity::insert(&self.write_actor, &config).await?;`

   That's it — one word changes. The repo function owns everything else.

5. Keep `pool` on the struct for read calls:
   - `my_entity::find_all(&self.pool).await?` stays unchanged.

6. **Error mapping:** The repo function already returns `ModelError`. The
   service's `?` and `#[from]` on the service error type handle conversion
   automatically — no new `.map_err(...)` needed at the service boundary.

### Step 3: test_support.rs (seed factories)

The `seed_*` factory in `crates/core/src/test_support.rs` calls the repo's
write function directly. Update it to pass `&WriteActorHandle`. The factory
runs inside a test that uses `test_db()` — the canonical actor-aware test
setup that returns a `TestDb { pool, handle, _dir }`.

```rust
// After migration — use test_db() which spawns the actor for you:
let db = test_support::test_db().await;
let pool = db.pool.clone();
let user = test_support::seed_user(&pool, "admin", true).await;
let config = test_support::seed_webhook_config(&db.handle, &pool, "https://...", &["evt"], &user.id).await;
```

If a `seed_*` factory is used from repo-level tests that predate the actor and
can't easily spawn one, gate a direct-pool fallback behind `#[cfg(test)]`.
These fallbacks are temporary — they disappear when the repo's own test module
is rewritten post-migration.

### Step 4: Callers (main.rs)

1. Check `crates/mariner/src/main.rs` for the service construction site.
   The handle is available as `write_actor_handle` in `main()` (it was created
   when `WriteActor::new()` was called and `.spawn()` was invoked).

2. Update the constructor call to pass the handle:
   - **Before:** `WebhookService::new(pool.clone())`
   - **After:**  `WebhookService::new(pool.clone(), write_actor_handle.clone())`

3. Check `AppState` in `crates/api/src/` — if the service is stored there,
   the construction call inside `AppState::new()` needs the handle too.

### Step 5: API routes

1. Check `crates/api/src/routes/` for handlers that call this service.

2. If the handler constructs the service directly (not via `AppState`), it
   needs access to the `WriteActorHandle`. The handle should come from
   `AppState` (add it there if not already present).

3. If the handler just calls methods on a pre-constructed service stored in
   state, no change is needed — the service already carries the handle.

### Step 6: Verify

1. Run `cargo check` on the affected crates to verify compilation.

2. **Migrate tests to `test_db()`:** Every test that constructs the migrated
   service must use `test_support::test_db().await` instead of
   `test_support::test_pool().await`. `test_db()` is file-backed, actor-aware,
   and gives you `TestDb { pool, handle, _dir }` in one call.
   - Tests that only exercise read paths (no writes) may continue using
     `test_pool()` during transitional periods, but prefer `test_db()` for
     consistency.
   - Route-level tests in `crates/api/src/routes/` that call the service
     through `AppState` must override the webhook_service (or equivalent)
     field after construction with a service built from `test_db()`.

3. Run `cargo test --workspace` — all existing tests must pass.

4. Run `bash scripts/verify.sh` to pass the full gate (ADR-032).

5. Run the grep completion check from the write-actor plan (§5) to verify no
   direct write path remains for this entity's table outside the actor.

6. **Audit for leftover `test_pool()` calls** in test files touching the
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

### test_support::seed_* factory needs the handle

The `seed_*` factory currently calls the repo's write function with `pool`.
After migration, the repo function takes `&WriteActorHandle`. The canonical
path:

1. **Change the factory to accept `&WriteActorHandle`** — the factory
   signature changes from `seed_foo(pool, ...)` to `seed_foo(handle, pool, ...)`
   (or `seed_foo(db: &TestDb, ...)` if you prefer passing the whole `TestDb`).
   Every test that calls the factory already uses `test_db()`, so it has both
   `pool` and `handle` available:
   
   ```rust
   let db = test_support::test_db().await;
   let user = test_support::seed_user(&db.pool, "admin", true).await;
   let config = test_support::seed_webhook_config(&db.handle, &db.pool, "https://...", &["evt"], &user.id).await;
   ```

---

## Quick reference: actor convenience methods

These are called inside the **repo** functions, not the service.

```rust
// Insert one row.
handle.insert(
    TableName::UserFavorites,
    vec!["id", "user_id", "media_item_id", "created_at"],
    vec![SqlValue::text(id), SqlValue::text(uid), SqlValue::text(iid), SqlValue::integer(now)],
).await?;

// Update rows matching a filter.
handle.update(
    TableName::PlaybackState,
    vec!["position_seconds", "updated_at"],      // SET columns
    vec![SqlValue::real(pos), SqlValue::integer(now)], // SET values
    vec!["user_id", "media_item_id"],            // WHERE columns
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
let (tx, rx) = oneshot::channel();
handle.send_high(WriteCommand::GenericInsert {
    table: TableName::UserFavorites,
    columns: vec!["id", "user_id", "media_item_id", "created_at"],
    values: vec![SqlValue::text(id), SqlValue::text(uid), SqlValue::text(iid), SqlValue::integer(now)],
    reply: tx,
})?;
rx.await.map_err(|_| WriteError::NotRunning)??;
```
