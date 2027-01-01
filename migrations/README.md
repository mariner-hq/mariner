# Migrations

## The 0.1.0 schema: one migration per entity

`migrations/20260725000001_*.sql` … `20260725000018_*.sql` together are the
**complete schema for a fresh 0.1.0 install**. They replace the 80 incremental
migrations that built the schema between July and November 2026 (MAR-131); those
files are now only in git history.

The consolidation is by **entity**, not one system-wide dump: each file holds
one entity (or a cohesive entity group) in its *current, final* shape, its
tables, columns, defaults, `CHECK` constraints, foreign keys, `ON DELETE`
actions, unique/composite primary keys, explicit and partial unique indexes,
and, where they belong to that entity, its triggers. A table's indexes and
triggers always live in the file that owns the table; nothing is scattered
across files. No rows are inserted and there are no data migrations or
backfills.

The version prefix (`20260725000001` …) starts at the version of the original
first migration and increments by one. A development database created before
the consolidation therefore fails with a SQLx **checksum/version mismatch**
naming the first migration, instead of silently layering the new files on top of
an already-built schema. That failure is the intended signal for a pre-baseline
dev database: recreate it (below). A deployed installation never reaches this
path through a normal upgrade — the shipped files are immutable (see *Shipped
migrations are immutable* below).

## Shipped migrations are immutable (append-only)

Every migration that has shipped in a release is immutable. SQLx stores each
applied migration's checksum in `_sqlx_migrations`; editing, deleting, renaming,
reordering, or reformatting a shipped `.sql` file makes an existing installation
fail startup with `VersionMismatch`. Each set has its own ledger:
`migrations/shipped.sha256` for the main database and
`migrations/events/shipped.sha256` for the events sidecar. Each records the
sha256 of every shipped migration, in strictly increasing version order
(ADR-109).

The guard runs in CI and locally:

```sh
bash scripts/check-migrations-append-only.sh
```

It fails when a ledger entry's migration is modified, missing, or renamed, or
on an unrecorded `.sql` file, a malformed filename, or a version that is not
strictly increasing. A migration deleted together with its ledger line is
caught by the schema snapshot check (`scripts/check-migration-schema.sh`), not
by the guard alone. New migrations after the 0.1.0 baseline are appended with a
timestamped filename in version order:

| File | Purpose |
|------|---------|
| `20261208000001_media_probe_state.sql` | per-item probe verdicts |
| `20261215000001_metadata_refresh_state.sql` | scheduled metadata refresh state |
| `20261217000001_show_title_identity.sql` | durable Unicode-aware TV show title key |
| `20261217000002_library_language_and_localized_metadata.sql` | per-library language, localized metadata, alternate titles |
| `20261217000003_person_translations.sql` | display-only localized people names |
| `20261218000001_scanner_identity_collisions_and_episode_gaps.sql` | relink identity, present-only episode uniqueness, collision records, provider episode gaps |
| `20261219000001_hash_opaque_tokens.sql` | invalidate legacy plaintext tokens; add share-token management id |
| `20261219000002_media_color_metadata.sql` | additive color-space/range and HDR side-data columns on `media_technical_info` |
| `20261219000003_download_hdr.sql` | record requested HDR flag and delivered dynamic range on `downloads` |
| `20261221000001_genre_taxonomy.sql` | canonical genre keys and rebuilt media-item genre join |
| `20261225000001_playback_sync.sql` | viewer revisions and retry receipts |
| `20261226000002_movie_affinity.sql` | nullable provider-scoped movie franchise and bounded membership, billing and genre lookup indexes |
| `20261226000003_movie_match_evidence.sql` | current movie match evidence on the metadata row, separate from historical ID ownership |
| `20261228000001_lifetime_plays.sql` | independent progress resets and monthly watch credits |
| `20261230000002_installation_state.sql` | singleton installation state with a nullable setup completion timestamp |
| `20270101000008_session_pagination.sql` | newest-first session indexes for all accounts and per-account pages |
| `20270101000009_audio_track_metadata.sql` | nullable audio track title and default, commentary and visual impairment flags, initially false for existing tracks |

Note: the 0.1.0–0.2.1 releases shipped the 18-file baseline with the old
`scripts/schema/0.1.0.schema` comment line; the migration runner reconciles that
exact comment-only checksum difference at boot so those databases upgrade
forward (see `crates/db/src/db.rs` and `docs/testing.md`).

The events sidecar has its own migration set under `migrations/events/`:

| File | Purpose |
|------|---------|
| `events/20261218000001_activity_feed.sql` | baseline `activity_feed` schema for `events.db` |

When you add a new migration, append its manifest entry — never rewrite an
existing one:

```sh
bash scripts/check-migrations-append-only.sh --record-new
```

`--record-new` only appends files whose version is strictly greater than the
highest recorded version. It refuses to run while any existing entry is
modified, deleted, or missing, so it cannot be used to bless an in-place edit.
If it refuses because an existing entry changed, revert the edit and put the
schema change in a new migration.

## Changing the schema

- **Always:** add a new timestamped migration after the highest shipped version
  (`YYYYMMDDHHMMSS_description.sql`; ADR-030/074 rules apply). The change must
  be additive and upgrade-safe under the founding premise: existing databases
  migrate forward without data loss. Never rewrite a shipped file, including
  the 0.1.0 per-entity baseline. The old pre-0.1.0 practice of folding changes
  into an existing entity file is retired.
- **Events sidecar:** append events schema changes under `migrations/events/`
  with the same timestamp naming and immutability rules. The events database is
  disposable: there is no upgrade path for pre-ledger files (an `activity_feed`
  table with no applied migration row); startup rejects them with an error
  telling the operator to delete `events.db` and its `-wal`/`-shm` siblings.
- Record the new file with
  `bash scripts/check-migrations-append-only.sh --record-new`.
- Run `bash scripts/check-migration-schema.sh` to see the schema diff, and
  update the affected snapshot with `--update` only once you are certain the
  change is intended. Commit the new migration, its manifest, and the
  regenerated snapshot together.

The snapshot (`scripts/schema/applied.schema`) is an oracle, not a target: never
run `--update` to make a mismatch disappear before you are certain the mismatch
is the intended change, and never use it to accept an edit to a shipped
migration. A new migration must pass the append-only guard as well.

## Order and entity map

SQLite does not require referenced tables to exist when a `CREATE TABLE` runs,
so this order exists for readability and for the one real dependency: the FTS5
triggers in `search` reference the metadata, override and show tables. Files are
applied in filename (version) order, and that order is also the order below.

| # | File | Entity | Objects |
|---|------|--------|---------|
| 01 | `20260725000001_libraries.sql` | libraries | `libraries`, `duplicate_resolutions` + index |
| 02 | `20260725000002_identity.sql` | identity | `users`, `devices`, `sessions`, `profiles`, `profile_preferences`, `user_libraries` + indexes |
| 03 | `20260725000003_music.sql` | music | `artists`, `albums` + index |
| 04 | `20260725000004_tv.sql` | tv | `tv_shows`, `tv_seasons`, `tv_show_images`, `tv_show_trailers`, `tv_season_images`, `tv_season_trailers` + indexes |
| 05 | `20260725000005_media_items.sql` | media items | `media_items`, `media_item_images`, `media_item_trailers` + indexes |
| 06 | `20260725000006_taxonomy.sql` | taxonomy | `genres`, `collections`, `collection_items`, `media_item_genres`, `smart_playlists` + indexes |
| 07 | `20260725000007_people.sql` | people | `people`, `companies`, `people_images`, `media_item_cast`, `media_item_crew`, `media_item_companies` + indexes |
| 08 | `20260725000008_media_metadata.sql` | media metadata | `media_metadata`, `metadata_overrides`, `provider_ids`, `provider_scores` + indexes |
| 09 | `20260725000009_media_technical.sql` | media technical | `media_technical_info`, `media_audio_tracks` |
| 10 | `20260725000010_markers.sql` | markers | `media_markers`, `marker_analysis` + indexes |
| 11 | `20260725000011_playback.sql` | playback | `playback_state`, `user_favorites` + indexes |
| 12 | `20260725000012_themes.sql` | themes | `themes`, `theme_state` |
| 13 | `20260725000013_ops.sql` | ops | `jobs`, `job_runs`, `scheduled_tasks`, `task_runs`, `backups`, `app_settings` + indexes |
| 14 | `20260725000014_downloads.sql` | downloads | `downloads` + indexes |
| 15 | `20260725000015_subtitles.sql` | subtitles | `subtitles` + indexes |
| 16 | `20260725000016_trickplay.sql` | trickplay | `trickplay_data` |
| 17 | `20260725000017_social.sql` | social | `share_tokens`, `webhook_configs`, `activity_feed` + indexes |
| 18 | `20260725000018_search.sql` | search | FTS5 `search_index` + `search_index_rows` + `search_vocab`, and its nine maintenance triggers |

Grouping notes:

- **assets live with their owner.** Show/season artwork and trailers are in
  `tv`; media-item artwork and trailers are in `media_items`; people headshots
  are in `people`. There is no grab-bag "images" file.
- **`provider_ids` / `provider_scores` are polymorphic** (`entity_type`,
  `entity_id`) and belong to the metadata-enrichment entity, so they ship with
  `media_metadata`, not with each entity they describe.
- **`duplicate_resolutions`** is produced by an admin duplicate review over a
  library scan, so it ships with `libraries`.
- **`marker_analysis`** is the detection bookkeeping for the markers produced by
  `media_markers`, so both live in `markers` (`media_markers` also covers
  movies, which is why it is not in `tv`).
- **`smart_playlists`** is user curation over the taxonomy vocabulary, so it
  ships with `taxonomy`.
- **`search` is last** because its triggers fire on `media_metadata`,
  `metadata_overrides` and `tv_shows`. Its nine triggers are search-owned
  maintenance, not metadata-owned.
- **`downloads` comes after `ops`** because it references `jobs`.

## Recreate a pre-baseline development database

A development database created before the migration baseline has no upgrade
path. Stop the server, then delete the main SQLite database files and restart:

```sh
# Defaults from mariner.toml.example ([database] path = "./data/mariner.db").
rm -f data/mariner.db data/mariner.db-wal data/mariner.db-shm
# Optional, for a completely fresh slate (events.db is disposable; pre-ledger
# files are refused at boot and must be deleted to recreate the sidecar):
rm -f data/events.db data/events.db-wal data/events.db-shm
cargo run -p mariner
```

If you configured a different `[database].path` / `MARINER_DATABASE__PATH`,
delete that file (and its `-wal`/`-shm` siblings) instead. On the next start
SQLx applies every per-entity migration in order and the server recreates the
first admin account through `POST /api/v1/auth/register`.

Do **not** try to repair an old development file by editing a migration or by
inserting rows into `_sqlx_migrations`; delete the file.

## Verifying the schema

The reproducible check applies every `migrations/*.sql` file and every
`migrations/events/*.sql` file, each set in filename (version) order, to its own
fresh in-memory SQLite database and compares normalized `sqlite_master` dumps
against the checked-in snapshots `scripts/schema/applied.schema` and
`scripts/schema/events-applied.schema`. The CI gate runs both the append-only
manifest checks and both schema checks:

```sh
bash scripts/verify/migration-schema.sh
```

Or run the schema comparison alone:

```sh
bash scripts/check-migration-schema.sh
```

Normalization strips SQL comments, whitespace and plain identifier quoting and
compares SQL tokens, so formatting changes do not fail the guard while any real
schema change (table, column, constraint, index, trigger, FTS5 object) does. The
snapshot was generated from the pre-consolidation migration history and is
**not** applied. Splitting or regrouping the files cannot change its result as
long as every object's DDL text is carried over unchanged.

To inspect the schema by hand:

```sh
CAT=migrations/*.sql
cat $CAT > /tmp/mariner-schema.sql
sqlite3 /tmp/mariner-schema.db < /tmp/mariner-schema.sql
sqlite3 /tmp/mariner-schema.db .schema
```

## Rollback: there is no down migration

SQLx migrations are **forward-only**, and the 0.1.0 schema deliberately has no
`down` counterpart. Do not invent one: a down migration that drops or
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
newer migrations into an older binary. The full operator procedure, RPO/RTO,
marker behavior, corrupt-DB recovery, `/api/v1/health/ready` + `quick_check`
verification, lives in [the backup and recovery guide](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/backups.md).

The migration set follows the schema conventions the incremental history ended
with: TEXT UUID v7 primary keys, `ON DELETE RESTRICT` by default (cascades are
registered in `scripts/adr/cascade-allowlist.txt`), Unix-seconds INTEGER
timestamps, and compile-time-independent runtime `sqlx::query` calls.
