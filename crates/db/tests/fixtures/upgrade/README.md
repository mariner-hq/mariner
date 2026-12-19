# Cross-version upgrade fixtures (MAR-310)

These databases are **synthetic-only** snapshots of released Mariner schemas,
used by the ignored `upgrade_fixtures` integration test in
`crates/db/tests/upgrade_fixtures.rs` (run by
`scripts/verify/migration-upgrade.sh`). No production database or real user
data is ever used as a fixture.

Each fixture file was created by
`scripts/build-upgrade-fixtures.py`:

1. applying that release's `migrations/*.sql` files in order from its git tag,
2. recording the SQLx `_sqlx_migrations` rows with the exact SHA-384 checksums,
3. inserting fixed synthetic rows across users, profiles, libraries, media
   items, metadata, technical info, audio tracks, subtitles, markers,
   trickplay, playback state, favorites, and settings.

`manifest.json` maps every released tag to a fixture. Releases that ship an
identical migration set share one fixture file; a release that changes the
schema gets its own file.

## Adding a release

Before tagging a release, record its migration set from the working tree:

```bash
python3 scripts/build-upgrade-fixtures.py --record-release v0.4.0
```

To backfill an already-created tag:

```bash
python3 scripts/build-upgrade-fixtures.py --record-tag v0.4.0
```

Then verify the manifest covers every release tag:

```bash
python3 scripts/build-upgrade-fixtures.py --check
bash scripts/verify/migration-upgrade.sh
```
