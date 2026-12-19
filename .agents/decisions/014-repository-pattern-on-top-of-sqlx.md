---
id: 014
title: "Repository pattern on top of sqlx"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-014.sh
---

# ADR-014: Repository pattern on top of sqlx

## Rule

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

**Amendment (2026-10-03):** the "each built on `sqlx::query_as!`" wording
was stale at the time -- the code used runtime `sqlx::query`/`query_as`/
`query_scalar` with no compile-time query macros, no `.sqlx` directory, and no
`DATABASE_URL`. Separately, pool init, migrations, and `DbError` moved from
`crates/mariner/src/db.rs` into `mariner-db` (ADR-073).

**Amendment (2026-11-29):** the macro-checking wording above is active again.
ADR-003 now requires static repository SQL to use `sqlx::query!` /
`query_as!` / `query_scalar!` against the checked-in `.sqlx` offline metadata
(conversion is incremental). Dynamic SQL -- the browse compiler, `IN (...)`
list builders, and the write-actor templates -- stays on runtime
`QueryBuilder`/`query*` calls and is audited, as ADR-003 states.

**Amendment (2026-10-04):** the repository layer now lives in `mariner-db`
(`crates/db/src/models/`) and the write templates in
`crates/db/src/write_actor.rs`; the paths above are superseded by ADR-073.

**Amendment (2026-12-15):** `services/ops/backup_scrub.rs` may run scrub SQL with
rusqlite against a standalone backup snapshot file; it never writes the live
database. The guard explicitly exempts that file for this snapshot-only path.

**Amendment (2026-12-19):** the migration runner in `crates/db/src/db.rs` may
update `_sqlx_migrations` checksum bookkeeping while reconciling the exact
comment-only baseline checksum difference from 0.1.0–0.2.1 installs. That table
is owned by SQLx before application repositories open, is not application data,
and is explicitly exempted by the guard.

## Enforcement

- `scripts/adr/guards/adr-014.sh` — enforces this decision.
