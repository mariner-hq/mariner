# Database recovery runbook

Operator procedure for backing up, restoring, and recovering Mariner's main
SQLite database. It documents the behavior that ships in 0.1.0 — no
downtime-free restore, no automatic backup schedule, no down migrations.

- **Scope:** `database.path` (default `./data/mariner.db`) and its
  `-wal`/`-shm` siblings.
- **Not in a backup:** `database.events_path` (default `./data/events.db`) and
  every cache directory (subtitles, HLS, trickplay, downloads). A restore
  replaces library content, users, settings overrides, schedules, sessions,
  and the backups list; it does not touch `events.db` or cached media.

---

## RPO / RTO expectations

| Metric | 0.1.0 reality |
|---|---|
| **RPO** (data you can lose) | The time since the last successful backup. Backups are **manual** in 0.1.0: an admin creates one from `/admin/backups` or `POST /api/v1/backups`. There is no automatic schedule. |
| **RTO** (time to serve again) | Request the restore, restart the process (it copies the backup over the live DB at boot), then wait for migrations + `PRAGMA quick_check` + `/api/v1/health/ready`. For a typical home library this is seconds to a couple of minutes, dominated by the DB size and disk speed. |

Two consequences worth planning for:

1. **The backups directory is usually on the same volume as the DB.** A disk
   failure loses both. Copy the backup file off-host (download it from the
   admin page or `GET /api/v1/backups/{id}`) and keep it outside the server.
2. **A restore is a full rollback to the backup point.** Everything created
   after that point — users, sessions, settings, scan schedules, watch state,
   the backups list itself — is gone. Restore is not a merge.

---

## Create a backup

From the admin UI: **Administration → Backups → Create**.

Or over the API (admin session required; the session cookie is
`mariner_session`):

```bash
BASE=https://mariner.example

# 1. Sign in and keep the session cookie.
curl -fsS -c mariner.cookies \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"…"}' \
  "$BASE/api/v1/auth/login"

# 2. Create the backup (synchronous — 201 means the file is complete).
curl -fsS -b mariner.cookies -X POST "$BASE/api/v1/backups"

# 3. List backups (newest first).
curl -fsS -b mariner.cookies "$BASE/api/v1/backups"

# 4. Download one for off-host storage.
curl -fsS -b mariner.cookies \
  -o mariner-backup.db "$BASE/api/v1/backups/<id>"
```

The service uses SQLite's **online backup API**, not a file copy, so it is
safe while the server is running and the write actor holds the WAL. Files are
named `<server>_<UTC timestamp>_mariner_backup.db` and land in
`database.backups_dir` (default `./data/backups`, created on first use).

### Verify a backup before you need it

A backup is a plain SQLite file. Check it on the host (or after copying it
off-host):

```bash
sqlite3 data/backups/<server>_<timestamp>_mariner_backup.db <<'SQL'
PRAGMA quick_check;                              -- must print: ok
SELECT COUNT(*) FROM _sqlx_migrations;           -- schema ledger present (18 for the 0.1.0 schema)
SELECT COUNT(*) FROM users;                      -- your account should be here
SQL

sha256sum data/backups/<server>_<timestamp>_mariner_backup.db
```

When a restore is requested, the server performs the same validation itself:
`PRAGMA quick_check` must return `ok`, and the `users` and `_sqlx_migrations`
tables must exist. A truncated, corrupt, or foreign SQLite file is rejected
before it can replace the live DB.

---

## Restore a backup

Restore is **not** applied while the server is running. It writes a marker
(`<backups_dir>/restore.pending`), returns `202 Accepted` with
`restart_required: true`, and the next boot applies the swap before any
database connection opens.

### 1. Request the restore

Admin UI: **Administration → Backups → Restore** on the chosen row.

Or over the API:

```bash
curl -fsS -b mariner.cookies \
  -X POST "$BASE/api/v1/backups/<id>/restore"
# → 202 {"restart_required":true,"message":"Restore will be applied on the next restart …"}
```

Download the chosen backup first if you want a copy of the *current* database
state. After the restore you are back at the backup point.

### 2. Restart the server

This is a full stop, not a reload: active playback sessions, HLS transcodes,
and downloads are interrupted.

```bash
# systemd / bare binary
sudo systemctl restart mariner
# or: stop the process and start it again

# Docker
docker compose restart mariner
```

On boot, before opening the DB, the server:

1. reads `<backups_dir>/restore.pending`,
2. refuses a path outside the backups directory,
3. verifies the backup file (`quick_check`, `users`, `_sqlx_migrations`),
4. copies it over `database.path`,
5. deletes stale `database.path-wal` and `database.path-shm`,
6. deletes the marker and logs a warning that the DB was restored.

If any step fails, the **existing database is kept** (the server never bricks
itself). Missing files remove the marker; a corrupt backup keeps it for
investigation.

### 3. Confirm the restore

```bash
# Readiness: DB ping + required external tools (ffmpeg/ffprobe).
curl -fsS "$BASE/api/v1/health/ready"
# → {"status":"ok"}

# Direct integrity check on the live DB.
sqlite3 data/mariner.db "PRAGMA quick_check;"   # must print: ok
```

Sign in with the admin account **as it existed at the backup point** — the
restore also rolls back the user table. The backups list reverts to the
snapshot too, so the restored DB may show zero backups even though the backup
file is still on disk (backup files are not deleted by a restore).

---

## When things go wrong

### The restore marker is stale or wrong

Before a restart, cancel a pending restore by deleting the marker:

```bash
rm data/backups/restore.pending
```

Nothing else changes; the server keeps the current DB.

### Boot logs "corrupt backup file" and keeps the marker

The live DB is intact and the server booted with it. Either:

- fix/replace the backup file, then restart to retry, or
- delete `restore.pending` to cancel.

### Boot logs "missing backup file"

The marker is removed automatically and the server boots with the existing
DB. Re-create the backup (or copy a verified file into `backups_dir`) and
request the restore again.

### The live database itself is corrupt

Symptoms: startup exits with a `quick_check`/database-integrity error.
Recovery is a manual copy — the automatic path only runs from a marker:

```bash
# 1. Stop the server.
sudo systemctl stop mariner

# 2. Preserve the corrupt files (do not overwrite them until recovery works).
mv data/mariner.db      data/mariner.db.corrupt
mv data/mariner.db-wal  data/mariner.db.corrupt-wal 2>/dev/null || true
mv data/mariner.db-shm  data/mariner.db.corrupt-shm 2>/dev/null || true

# 3. Copy in the newest VERIFIED backup. The file must be owned/readable by
#    the server user. In the Docker image that is `mariner` (uid 1000); for a
#    bare install use whatever user runs the service.
cp data/backups/<verified-backup>.db data/mariner.db
sudo chown <server-user>:<server-group> data/mariner.db

# 4. Start the server and confirm.
sudo systemctl start mariner
curl -fsS http://127.0.0.1:7797/api/v1/health/ready
sqlite3 data/mariner.db "PRAGMA quick_check;"
```

Keep `data/mariner.db.corrupt*` until the restored server has been verified;
if the copy was not usable, put the old files back and try the next backup.

### Nothing restores because ffmpeg is missing

`/api/v1/health/ready` checks both the DB and the external tools. A 503 with
"ffmpeg" / "ffprobe" in the message is a deployment problem, not a restore
problem — install them (single-binary path) or use the Docker image, then
recheck readiness.

---

## Migrations and rollback

SQLx migrations are **forward-only**. The 0.1.0 schema (`migrations/20260725000001_*`
… `20260725000018_*`, one migration per entity) has no down migration, and the
project does not invent one: there is no supported `sqlx migrate revert` path.

To roll back a bad upgrade, roll the **data** back instead of the schema:

1. Before upgrading, create a backup with the currently running version
   (§Create a backup) and verify it.
2. Upgrade and restart.
3. If the new version is wrong or the upgrade corrupts data, stop the server,
   run the **previous** binary, and restore the pre-upgrade backup
   (§Restore a backup). The restore also reverts `_sqlx_migrations` to the
   pre-upgrade ledger, so the older binary sees a schema it knows.

Never copy a backup taken after newer migrations into an older binary and
call it a rollback: the older migrator cannot validate a ledger containing
versions it does not ship. Backups are also schema-versioned artifacts —
keep the server version next to the backup file.

For the pre-migration-consolidation development-database reset procedure, see
[`migrations/README.md`](../../migrations/README.md).

---

## Quick reference

| Action | Where |
|---|---|
| Create / list / download / delete / restore | Admin UI `/admin/backups`, or `/api/v1/backups` |
| Pending restore marker | `<database.backups_dir>/restore.pending` |
| Cancel a restore | delete the marker before restarting |
| Verify a backup or the live DB | `sqlite3 <file> "PRAGMA quick_check;"` → `ok` |
| Verify the running server | `GET /api/v1/health/ready` → `{"status":"ok"}` |
| Schema ledger | `_sqlx_migrations` (one row per 0.1.0 entity migration) |
| Backup cadence | Manual in 0.1.0; schedule it yourself and copy files off-host |
