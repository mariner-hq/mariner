---
id: 003
title: "Database -- SQLite via sqlx"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-003.sh
  - scripts/verify/sqlx-offline.sh
---

# ADR-003: Database -- SQLite via sqlx

## Rule

- Metadata store: SQLite (single-file, matches the single-binary /
  low-footprint goal)
- Query layer: sqlx. **Static** queries are compile-time checked with the
  `sqlx::query!` / `query_as!` / `query_scalar!` macros; the macro output is
  validated against the checked-in `.sqlx/` offline metadata, so a column
  rename, type change, or SQL-text edit is a `cargo check` error, not a
  runtime surprise.
- Every build in this repo sets `SQLX_OFFLINE=true` (`.cargo/config.toml`,
  and exported by `scripts/verify/lib.sh`). No live database is needed to
  build, lint, or test.
- `.sqlx/` is committed source, not a local cache: regenerate and commit it
  whenever a macro's SQL text or a migration changes. A stale `.sqlx/` fails
  the `sqlx-offline` gate.
- **Dynamic SQL is the deliberate exception.** Query text assembled at
  runtime stays on `sqlx::QueryBuilder` / runtime `query*` calls and is
  audited by review: the browse compiler
  (`crates/db/src/models/browse_query/`), filter/sort builders, `IN (...)`
  list expansion, and the single-writer templates
  (`crates/db/src/write_actor/`). Macros cannot express a composed query, so
  these are not "unfinished conversions"; everything static inside a
  repository function should still be macro-checked.
- Migrations: sqlx migrations in `migrations/` for the main database and
  `migrations/events/` for the events sidecar, each embedded and applied on
  startup through its own immutable ledger (ADR-109)
- No ORM (Diesel, SeaORM) -- sqlx's macro-checked raw SQL keeps `core`
  lightweight and avoids introducing a second query DSL

### Regenerating `.sqlx/`

The offline metadata is generated from a database built only from
`migrations/` (the 0.1.0 per-entity set) and must be produced with the sqlx-cli
version matching the workspace `sqlx` dependency (0.9.x today):

```sh
cargo install sqlx-cli --version 0.9.1 --locked \
  --no-default-features --features sqlite,rustls

cargo sqlx database setup --database-url sqlite:///tmp/mariner-sqlx-prepare.db
cargo sqlx prepare --workspace --database-url sqlite:///tmp/mariner-sqlx-prepare.db \
  -- --all-targets
```

`--all-targets` keeps macros that only appear in tests in the cache too.
Commit the resulting `.sqlx/` files.

Checking is the inverse (`scripts/verify/sqlx-offline.sh`, CI job
`sqlx-offline`): it creates a throwaway database from `migrations/`, runs
`cargo sqlx prepare --check --workspace -- --all-targets`, and fails if the
generated metadata differs from the committed set. It fails (rather than
silently skipping) when sqlx-cli is missing.

**Amendment (2026-11-29, A4 slice):** the code previously used runtime
`query*` calls only; the macros are now enabled starting with a
representative static slice (`library::find_by_id/find_all/count`,
`media_item::find_by_id`, `user::find_by_id`). The conversion is incremental
by design: remaining static queries keep working as raw calls and move over
as they are touched, while dynamic SQL stays raw permanently.

**Amendment (2026-12-19):** all static SQL under `crates/db/src/models/` is
now compile-time checked. The guard bans raw runtime `sqlx::query*` in
non-test model files with no allowlist; `QueryBuilder` remains the sanctioned
dynamic path named above.

## Enforcement

- `scripts/adr/guards/adr-003.sh` — bans ORMs, requires migrations, requires
  a non-empty `.sqlx/` cache and `SQLX_OFFLINE=true`, and bans raw runtime
  `sqlx::query*` calls in non-test production model files.
- `scripts/verify/sqlx-offline.sh` — fails when `.sqlx/` is stale against a
  database built from `migrations/` (CI job `sqlx-offline`).
- `scripts/verify/migration-schema.sh` — applies `migrations/*.sql` and
  `migrations/events/*.sql` to separate fresh databases and compares each
  normalized `sqlite_master` snapshot with its checked-in schema snapshot
  (CI job `migration-schema`).
