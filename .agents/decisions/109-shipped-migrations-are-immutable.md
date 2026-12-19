---
id: 109
title: "Shipped migrations are immutable; schema changes are appended"
status: accepted
area: backend
date: 2026-12-16
enforced_by:
  - scripts/adr/guards/adr-109.sh
---

# ADR-109: Shipped migrations are immutable; schema changes are appended

## Rule

1. A migration that has shipped in a release is immutable. Never edit, delete,
   rename, reorder, or reformat it in place. SQLx records each applied
   migration's checksum in `_sqlx_migrations`; an in-place edit makes every
   existing installation fail startup with `VersionMismatch`.
2. Every schema change is a new migration named
   `<YYYYMMDDHHMMSS>_<description>.sql` with a version strictly greater than
   every shipped version. It is additive and forward-only under the founding
   premise: existing data upgrades without loss. The pre-0.1.0 practice of
   folding changes into an existing entity file is retired.
3. Each migration set has its own checked-in append-only ledger:
   `migrations/shipped.sha256` for the main database and
   `migrations/events/shipped.sha256` for the events sidecar. Each ledger is
   sorted by version (`<sha256>  <filename>`); new migrations are recorded by
   `bash scripts/check-migrations-append-only.sh --record-new`, which only
   appends entries and refuses to rewrite existing ones. Ledgers are never
   regenerated in bulk.
4. CI runs the guard across both sets. For entries recorded in either manifest,
   it fails when a shipped migration is modified, missing, or renamed; it also
   fails on an unrecorded `.sql` file, a malformed filename, or a version that
   is not strictly increasing. Deleting a migration together with its manifest
   line is caught by the schema snapshot checks in
   `scripts/verify/migration-schema.sh` and by compile-time SQL references,
   not by the guard alone.
5. `scripts/schema/applied.schema` and `scripts/schema/events-applied.schema`
   may be refreshed with `--update` only after an intentional schema change
   carried by a new migration. A snapshot is never a way to accept an edit to a
   shipped migration.
6. The upgrade-safe path is tested for the main database: a database migrated
   on the previous migration set upgrades forward preserving data, and an
   edited applied migration fails with `VersionMismatch`. The events sidecar is
   deliberately disposable: pre-ledger `events.db` files are rejected at boot
   with an instruction to delete them, not upgraded in place.

## Enforcement

- `scripts/adr/guards/adr-109.sh` — runs the standalone guard and checks the
  policy doc references the manifest.
- `scripts/check-migrations-append-only.sh` — the hash/append-only check,
  also invoked by `scripts/verify/migration-schema.sh`.
- `crates/db/src/db.rs` tests — previous-release data survives a forward
  upgrade; an in-place edit of an applied migration is rejected.

## Consequences

- Existing databases upgrade forward; no user data is lost to a refactor.
- Schema changes carry the timestamp of their release rather than living
  inside an entity file; the entity map in `migrations/README.md` covers the
  0.1.0 baseline, and newer migrations are listed by timestamp order.
- A pre-baseline development database remains the one intentional mismatch:
  recreate it rather than editing a migration.
- The 0.1.0–0.2.1 releases recorded the baseline with the old
  `scripts/schema/0.1.0.schema` comment; the migration runner reconciles that
  exact comment-only checksum difference before migrating, so those released
  databases still upgrade forward without editing shipped files.
