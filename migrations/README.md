# Migrations

## The 0.1.0 baseline

`20260725000001_baseline.sql` is the **complete schema for a fresh 0.1.0
install**. It replaces the 80 incremental migrations that built the schema
between July and November 2026 (MAR-131); those files are now only in git
history. The baseline is the sole source of truth for a fresh database: there
is no pre-baseline migration path and no data backfill.

The file is a schema-equivalent dump of the final result of that history —
tables, columns, types, defaults, `CHECK` constraints, foreign keys,
`ON DELETE` actions, unique/composite primary keys, explicit and partial
unique indexes, the FTS5 search tables (`search_index`, `search_vocab`) and
their nine maintenance triggers. No rows are inserted.

The version prefix (`20260725000001`) is deliberately the version of the
original first migration. A development database created before the
consolidation therefore fails with a SQLx **checksum/version mismatch** naming
this migration, instead of silently layering the baseline on top of an
already-built schema. That failure is the intended signal: recreate the dev
database (below).

## Recreate a pre-baseline development database

The repo is WIP and pre-release — there is no production data to preserve.
Stop the server, then delete the main SQLite database files and restart:

```sh
# Defaults from mariner.toml.example ([database] path = "./data/mariner.db").
rm -f data/mariner.db data/mariner.db-wal data/mariner.db-shm
# Optional, for a completely fresh slate (the events DB has no migrations):
rm -f data/events.db data/events.db-wal data/events.db-shm
cargo run -p mariner
```

If you configured a different `[database].path` / `MARINER_DATABASE__PATH`,
delete that file (and its `-wal`/`-shm` siblings) instead. On the next start
SQLx applies the baseline and the server recreates the first admin account
through `POST /api/v1/auth/register`.

Do **not** try to repair an old development file by editing the baseline or
by inserting rows into `_sqlx_migrations`; delete the file.

## Verifying the schema

The reproducible check applies every `migrations/*.sql` file, in filename
(version) order, to a fresh in-memory SQLite database and compares a
normalized `sqlite_master` dump against the frozen snapshot
`scripts/schema/0.1.0.schema`:

```sh
bash scripts/check-migration-schema.sh
```

Normalization strips SQL comments, whitespace and plain identifier quoting and
compares SQL tokens, so formatting changes do not fail the guard while any
real schema change (table, column, constraint, index, trigger, FTS5 object)
does. The snapshot was generated from the pre-consolidation migration history
and is **not** applied.

To inspect the schema by hand:

```sh
sqlite3 /tmp/mariner-schema.db < migrations/20260725000001_baseline.sql
sqlite3 /tmp/mariner-schema.db .schema
```

## Changing the schema

- **Before 0.1.0 ships:** fold the change into `20260725000001_baseline.sql`,
  then run `bash scripts/check-migration-schema.sh --update` and commit both
  the baseline and the snapshot.
- **After 0.1.0 ships:** add a new timestamped migration after the baseline
  (`YYYYMMDDHHMMSS_description.sql`, ADR-030/074 rules apply). Never rewrite
  the baseline once it has shipped. Update the snapshot only for intentional
  schema changes.

## Rollback: there is no down migration

SQLx migrations are **forward-only**, and the 0.1.0 baseline deliberately has
no `down` counterpart. Do not invent one: a down migration that drops or
reconstructs columns cannot restore the data it discarded, and running it
against a database from a different schema version is exactly the failure the
forward-only policy avoids.

Roll back by rolling the **data** back with a backup taken before the upgrade:

1. Before upgrading, create and verify a backup with the currently running
   version (admin UI → Backups, or `POST /api/v1/backups`).
2. Upgrade and start the new version.
3. If the upgrade must be undone, stop the server, run the **previous**
   binary, and restore the pre-upgrade backup. The restore also reverts
   `_sqlx_migrations` to the ledger the previous binary shipped, so it can
   validate the schema.

A backup is a schema-versioned artifact: never restore a backup taken after
newer migrations into an older binary. The full operator procedure — RPO/RTO,
marker behavior, corrupt-DB recovery, `/api/v1/health/ready` + `quick_check`
verification — lives in [`docs/runbook/recovery.md`](../docs/runbook/recovery.md).

The baseline follows the schema conventions the incremental history ended
with: TEXT UUID v7 primary keys, `ON DELETE RESTRICT` by default (cascades are
registered in `scripts/adr/cascade-allowlist.txt`), Unix-seconds INTEGER
timestamps, and compile-time-independent runtime `sqlx::query` calls.
