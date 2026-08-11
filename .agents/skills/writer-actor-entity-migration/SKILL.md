---
name: writer-actor-entity-migration
description: Migrates a single repository entity from direct SqlitePool writes to the WriteActor pattern. Accepts a repo path (e.g., crates/core/src/models/favorite/repo.rs), analyzes the entity for complexity and dependencies, reports a migration plan with effort estimates, asks for permission, then executes bottom-up: repo → service → API routes. Use when the user asks to migrate an entity to the WriteActor, to wire a service through the single-writer architecture, or to apply the write-actor plan to a specific repo.
---

# Writer-Actor Entity Migration

You migrate one entity at a time from the old pattern (repo writes directly to
`SqlitePool`) to the new pattern (writes go through `WriteActorHandle` stored
on the service). You work bottom-up: repo first, then service, then API routes,
then tests. You never change more than one entity per invocation unless a
hard dependency forces it.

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

For simple entities: rewrite the service to call `self.write_actor.insert()`,
`.update()`, `.delete()`, or `.upsert()` (the convenience methods on
`WriteActorHandle`). These send `GenericInsert` / `GenericUpdate` /
`GenericDelete` / `GenericUpsert` commands through the low-priority channel
and await the oneshot reply.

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
   - If the service struct doesn't have `write_actor: WriteActorHandle`, you
     add it and update `new()` + callers.
   - `main.rs` likely already passes the handle — check that the call site
     matches the new signature. If it doesn't, update `main.rs` too.

3. **Does the service have a `new_for_test()` constructor?**
   - If not, add one gated on `#[cfg(feature = "test-utils")]` that takes
     only `SqlitePool` and writes directly (bypasses the actor). This keeps
     the test suite green without spawning a WriteActor per test.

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
**Test impact:** <"new_for_test keeps them green" | "N tests need updating">
```

Then ask: "Proceed with this migration?" Wait for the user's explicit yes.

---

## Phase 4 — Execute the migration (bottom-up)

When the user says yes, execute in this order. Never skip a step.

### Step 1: The repo module

For **simple** entities:

1. Read the repo's write functions one more time — note the exact SQL,
   columns, bind values, and which ones are idempotent (`INSERT OR IGNORE`,
   `ON CONFLICT`).

2. Do NOT delete the repo's write functions. Instead, keep them but mark
   them as `#[allow(dead_code)]` until the end of the migration. This
   prevents breaking intermediate compilation states. After the service is
   fully migrated and compiling, you can remove the dead functions.

3. If the repo write function returns a value (e.g. `UserFavorite` from an
   INSERT RETURNING), note that the generic actor commands return `()`.
   The service must be adjusted to NOT depend on that return value. This is
   acceptable because:
   - `FavoriteService::add` already ignores the return value
   - `PlaybackService::update_position` already ignores it
   - If the service DOES need the return value, you must use a
     `oneshot::channel` with a custom reply type, or restructure the service
     to not need it. Report this as a blocker before proceeding.

For **complex** entities: skip the repo step entirely — these already have
specific `WriteCommand` handlers in `write_actor.rs`. Move to Step 2.

### Step 2: The service

1. Add `use crate::write_actor::{WriteActorHandle, TableName, SqlValue};`
   (remove unused `WriteCommand` import if present).

2. Add `write_actor: WriteActorHandle` to the struct.

3. Update `new()` to accept `WriteActorHandle` and store it.

4. Add or update `new_for_test()`:
   ```rust
   /// Constructor for tests — writes directly to the pool, bypassing the
   /// WriteActor. Only available when the `test-utils` feature is enabled.
   #[cfg(feature = "test-utils")]
   pub fn new_for_test(pool: SqlitePool) -> Self {
       // Create a noop handle — tests never send through the actor.
       use crate::write_actor::WriteActorHandle;
       Self {
           pool,
           write_actor: WriteActorHandle::noop(),
       }
   }
   ```
   Note: `WriteActorHandle::noop()` must exist. If it doesn't, implement it
   as a method that creates a handle whose channels are disconnected (send
   returns `Err(NotRunning)`). Tests using `new_for_test` never call the
   write methods, so this is safe.

5. For each write call site in the service:
   - **Before:** `favorite::add(&self.pool, owner, item_id).await?;`
   - **After:** `self.write_actor.insert(TableName::UserFavorites, columns, values).await?;`
   
   Map each repo function to the appropriate actor method:

   | Repo function | Actor method | Notes |
   |---|---|---|
   | `INSERT` / `INSERT OR IGNORE` | `handle.insert(table, columns, values)` | |
   | `UPDATE ... SET ... WHERE ...` | `handle.update(table, set_columns, set_values, filter_columns, filter_values)` | |
   | `DELETE ... WHERE ...` | `handle.delete(table, filter_columns, filter_values)` | |
   | `INSERT ... ON CONFLICT DO UPDATE` | `handle.upsert(table, columns, values, conflict_columns, update_columns)` | |
   | Multi-table in one tx (enrichment) | `handle.send_low(WriteCommand::EnrichItem { ... })` | Use specific variant |
   | Multi-table in one tx (probe) | `handle.send_low(WriteCommand::ProbeItem { ... })` | Use specific variant |
   | Batch insert (scan) | `handle.send_low(WriteCommand::InsertBatch { ... })` | Use specific variant |

   Use `send_high()` for user-initiated writes (e.g., toggling a favorite,
   updating playback position). Use `send_low()` for background writes
   (enrichment, probe, scan). The convenience methods (`insert`, `update`,
   `delete`, `upsert`) use `send_low()` by default — for user actions, use
   `send_high(WriteCommand::GenericInsert { ... })` directly.

6. Map `ModelError` to `ServiceError` at the service boundary:
   ```rust
   .await
   .map_err(|e| ServiceError::DatabaseError(e.to_string()))?
   ```

### Step 3: Callers (main.rs)

1. Check `crates/mariner/src/main.rs` for the service construction site.
   It may already pass `write_actor_handle` — in that case, verify the
   argument count matches the new constructor signature.

2. If the call site doesn't pass the handle yet, add it. The handle is
   available as `write_actor_handle` in `main()` (it was created when
   `WriteActor::new()` was called and `.spawn()` was invoked).

3. Check `AppState` in `crates/api/src/` — if the service is stored there,
   ensure the construction site also gets the handle.

### Step 4: API routes

1. Check `crates/api/src/routes/` for handlers that call this service.

2. If the handler constructs the service directly (not via `AppState`), it
   needs access to the `WriteActorHandle`. The handle should come from
   `AppState` (add it there if not already present).

3. If the handler just calls methods on a pre-constructed service stored in
   state, no change is needed — the service already carries the handle.

### Step 5: Clean up

1. Remove the now-unused repo write functions (the ones marked
   `#[allow(dead_code)]`).

2. Remove unused imports from both the repo and the service.

3. Run `cargo check` on the affected crates to verify compilation.

4. Run `cargo test --workspace` — all existing tests must pass. If tests
   fail because they construct the service without a handle, use
   `new_for_test()` in those tests.

5. Run `bash scripts/verify.sh` to pass the full gate.

---

## Phase 5 — Document

After the migration compiles and tests pass:

1. Update `.agents/tasks.md` — add a checkbox under WriteActor > Pending
   with the entity name, marked `[x]`.

2. If the entity's repo write functions were the LAST remaining direct
   write path for a category, note that in the task list.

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

### Entity's write function returns a value

The actor's generic commands return `()`. If the service deduplication logic
depends on the return value (e.g., `INSERT ... RETURNING *` to get the
existing row on conflict), you must either:

1. Restructure the service to not need it (preferred), or
2. Use a custom command with a typed reply channel.

Report which approach you'll take in Phase 3 before proceeding.

### WriteActorHandle::noop() doesn't exist

If you're the first to need it, implement it in `crates/core/src/write_actor.rs`:

```rust
impl WriteActorHandle {
    /// Create a handle whose channels are disconnected.
    /// Only for tests that use `new_for_test()` and never call write methods.
    #[cfg(feature = "test-utils")]
    pub fn noop() -> Self {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        Self {
            high_prio: Arc::new(std::sync::Mutex::new(tx.clone())),
            low_prio: Arc::new(std::sync::Mutex::new(tx)),
        }
    }
}
```

---

## Quick reference: actor convenience methods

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
```
