#!/usr/bin/env bash
# Binary-level backup create -> restore verification.
#
# Runs hermetically in a temp directory with synthetic data and stub
# ffmpeg/ffprobe executables: registers an admin, creates a library, creates
# a backup, mutates the live DB, requests the restore, restarts the real
# binary so the boot hook applies it, and verifies:
#   - the restored DB opens and passes quick_check/integrity_check/FK check
#   - core table counts match the backup file
#   - post-backup mutations are rolled back and key rows survive
#   - schema objects match the checked-in schema snapshot counts
#
# Usage: bash scripts/backup-restore-drill.sh --binary path/to/mariner
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BINARY=""
while [ $# -gt 0 ]; do
  case "$1" in
    --binary)
      [ $# -ge 2 ] || { echo "ERROR: --binary needs a path" >&2; exit 2; }
      BINARY="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,18p' "$0"; exit 0 ;;
    *)
      echo "ERROR: unknown argument '$1'" >&2; exit 2 ;;
  esac
done
[ -n "$BINARY" ] || { echo "ERROR: --binary is required" >&2; exit 2; }
case "$BINARY" in
  /*) ;;
  *) BINARY="$ROOT/$BINARY" ;;
esac
[ -x "$BINARY" ] || { echo "ERROR: binary not executable: $BINARY" >&2; exit 2; }

WORK="$(mktemp -d)"
SERVER_PID=""
cleanup() {
  if [ -n "$SERVER_PID" ] && kill -0 "$SERVER_PID" 2>/dev/null; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

mkdir -p "$WORK/bin" "$WORK/movies" "$WORK/shows" "$WORK/backups"
for tool in ffmpeg ffprobe; do
  cat > "$WORK/bin/$tool" <<'EOF'
#!/bin/sh
exit 0
EOF
  chmod +x "$WORK/bin/$tool"
done

PORT="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"

CONFIG="$WORK/mariner.toml"
cat > "$CONFIG" <<EOF
[server]
bind_address = "127.0.0.1"
port = $PORT

[database]
path = "$WORK/mariner.db"
events_path = "$WORK/events.db"
backups_dir = "$WORK/backups"
EOF

BASE="http://127.0.0.1:$PORT"
SERVER_PID=""

start_server() {
  # exec the server so $! is the server PID on every shell (including macOS bash).
  (
    cd "$WORK" || exit 1
    export PATH="$WORK/bin:$PATH"
    exec "$BINARY" "$CONFIG"
  ) >>"$WORK/serve.log" 2>&1 &
  SERVER_PID=$!
  local body=""
  for _ in $(seq 1 60); do
    body="$(curl -fsS "$BASE/api/v1/health" 2>/dev/null || true)"
    [ "$body" = '{"status":"ok"}' ] && return 0
    if ! kill -0 "$SERVER_PID" 2>/dev/null; then
      echo "ERROR: server exited during startup" >&2
      tail -30 "$WORK/serve.log" >&2
      return 1
    fi
    sleep 0.25
  done
  echo "ERROR: server did not become healthy (last: ${body:-<none>})" >&2
  tail -30 "$WORK/serve.log" >&2
  return 1
}

stop_server() {
  [ -n "$SERVER_PID" ] || return 0
  local pid="$SERVER_PID"
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  SERVER_PID=""
}

json_field() {
  python3 -c 'import json,sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1"
}

echo "── Backup/restore drill (binary: $BINARY)"
start_server
echo "  OK    server started (synthetic config + stub ffmpeg/ffprobe)"

REGISTER_BODY="$(python3 - <<'PY'
import json
print(json.dumps({
    "username": "drill-admin",
    "password": "drill-password-1",
    "display_name": "Drill Admin",
}))
PY
)"
REGISTER_RESPONSE="$(curl -fsS -X POST "$BASE/api/v1/auth/register" \
  -H 'Content-Type: application/json' -d "$REGISTER_BODY")"
TOKEN="$(printf '%s' "$REGISTER_RESPONSE" | json_field token)"
AUTH_HEADER="Authorization: Bearer $TOKEN"
echo "  OK    first admin registered"

create_library() {
  local name="$1" type="$2" path="$3"
  local body
  body="$(python3 -c 'import json,sys; print(json.dumps({"name": sys.argv[1], "type": sys.argv[2], "path": sys.argv[3]}))' "$name" "$type" "$path")"
  curl -fsS -X POST "$BASE/api/v1/libraries" \
    -H "$AUTH_HEADER" -H 'Content-Type: application/json' -d "$body"
}
create_library "Drill Movies" "movie" "$WORK/movies" >/dev/null
echo "  OK    library seeded before backup"

BACKUP_RESPONSE="$(curl -fsS -X POST "$BASE/api/v1/backups" -H "$AUTH_HEADER")"
BACKUP_ID="$(printf '%s' "$BACKUP_RESPONSE" | json_field id)"
[ -n "$BACKUP_ID" ] || { echo "ERROR: backup id missing" >&2; exit 1; }
BACKUP_FILE="$(find "$WORK/backups" -maxdepth 1 -name '*_mariner_backup.db' -print -quit)"
[ -n "$BACKUP_FILE" ] && [ -f "$BACKUP_FILE" ] || {
  echo "ERROR: backup file not found under $WORK/backups" >&2
  exit 1
}
echo "  OK    backup created ($(basename "$BACKUP_FILE"))"

# Mutate the live database after the backup point; the restore must roll these back.
create_library "Post Backup Show" "tv" "$WORK/shows" >/dev/null
curl -fsS -X POST "$BASE/api/v1/backups" -H "$AUTH_HEADER" >/dev/null
OTHER_BACKUP="$(find "$WORK/backups" -maxdepth 1 -type f -name '*_mariner_backup.db*' \
  ! -path "$BACKUP_FILE" ! -name '*-wal' ! -name '*-shm' ! -name '*-journal' -print -quit)"
test -s "$OTHER_BACKUP"
echo "  OK    post-backup mutation written (second library)"

RESTORE_RESPONSE="$(curl -fsS -X POST "$BASE/api/v1/backups/$BACKUP_ID/restore" -H "$AUTH_HEADER")"
RESTART_REQUIRED="$(printf '%s' "$RESTORE_RESPONSE" | json_field restart_required)"
[ "$RESTART_REQUIRED" = "True" ] || {
  echo "ERROR: restore response did not request restart: $RESTORE_RESPONSE" >&2
  exit 1
}
[ -f "$WORK/mariner.db.restore/pending" ] || {
  echo "ERROR: local restore marker was not written" >&2
  exit 1
}
echo "  OK    restore accepted and marker written"

stop_server
python3 - "$BINARY" "$CONFIG" "$WORK" <<'PY'
import os, subprocess, sys
from pathlib import Path
binary, config, work = sys.argv[1:]
state = Path(work) / "mariner.db.restore"
owner = state / ".mariner-restore-v1"
pending = state / "pending"
before = pending.read_bytes()
held = owner.rename(state / "held")
env = dict(os.environ, PATH=work + "/bin:" + os.environ["PATH"])
result = subprocess.run([binary, config], cwd=work, env=env, timeout=10,
                        capture_output=True, text=True)
assert result.returncode != 0 and "pending restore has no ownership record" in result.stdout + result.stderr, result
assert pending.read_bytes() == before and not owner.exists()
held.rename(owner)
PY
echo "  OK    missing ownership blocked startup and preserved the pending request"
mv "$WORK/backups" "$WORK/offline"
start_server
mkdir "$WORK/new"
create_library "After failed restore" "movie" "$WORK/new" >/dev/null
stop_server
if [ -d "$WORK/backups" ]; then
  mv "$WORK/backups" "$WORK/during-outage"
fi
mv "$WORK/offline" "$WORK/backups"
start_server
curl -fsS "$BASE/api/v1/libraries" -H "$AUTH_HEADER" |
  python3 -c 'import json,sys; assert "After failed restore" in [v["name"] for v in json.load(sys.stdin)]'
echo "  OK    backup storage returned; newer writes and administrator access survived"
curl -fsS -X POST "$BASE/api/v1/backups/$BACKUP_ID/restore" -H "$AUTH_HEADER" >/dev/null
stop_server
mv "$BACKUP_FILE" "$WORK/authorized.db"
cp "$OTHER_BACKUP" "$BACKUP_FILE"
start_server
test ! -e "$WORK/mariner.db.restore/pending"
curl -fsS "$BASE/api/v1/libraries" -H "$AUTH_HEADER" |
  python3 -c 'import json,sys; assert "After failed restore" in [v["name"] for v in json.load(sys.stdin)]'
stop_server
mv "$WORK/authorized.db" "$BACKUP_FILE"
start_server
curl -fsS "$BASE/api/v1/libraries" -H "$AUTH_HEADER" |
  python3 -c 'import json,sys; assert "After failed restore" in [v["name"] for v in json.load(sys.stdin)]'
echo "  OK    substituted snapshot rejected; returning the original did not replay the request"
curl -fsS -X POST "$BASE/api/v1/backups/$BACKUP_ID/restore" -H "$AUTH_HEADER" >/dev/null
stop_server
start_server
[ ! -e "$WORK/mariner.db.restore/pending" ] || {
  echo "ERROR: restore marker was not consumed at boot" >&2
  exit 1
}
echo "  OK    binary restarted, restore applied, marker consumed"

LOGIN_BODY="$(python3 - <<'PY'
import json
print(json.dumps({"username": "drill-admin", "password": "drill-password-1"}))
PY
)"
LOGIN_RESPONSE="$(curl -fsS -X POST "$BASE/api/v1/auth/login" \
  -H 'Content-Type: application/json' -d "$LOGIN_BODY")"
TOKEN="$(printf '%s' "$LOGIN_RESPONSE" | json_field token)"
AUTH_HEADER="Authorization: Bearer $TOKEN"

LIBRARIES="$(curl -fsS "$BASE/api/v1/libraries" -H "$AUTH_HEADER")"
python3 - "$LIBRARIES" <<'PY'
import json, sys
libraries = json.loads(sys.argv[1])
assert len(libraries) == 1, f"expected 1 restored library, got {len(libraries)}"
names = [library["name"] for library in libraries]
assert names == ["Drill Movies"], f"expected Drill Movies only, got {names}"
PY
echo "  OK    restored API shows exactly the pre-backup library (mutation rolled back)"

stop_server

python3 - "$WORK/mariner.db" "$BACKUP_FILE" "$ROOT/scripts/schema/applied.schema" "$ROOT/migrations" <<'PY'
import sqlite3
import sys
from pathlib import Path

db_path, backup_path, snapshot_path, migrations_dir = sys.argv[1:5]
expected_migrations = len(list(Path(migrations_dir).glob("*.sql")))
core_tables = [
    "users", "profiles", "libraries", "user_libraries", "media_items",
    "media_metadata", "playback_state", "user_favorites", "subtitles",
    "media_markers", "trickplay_data", "app_settings",
]

conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
try:
    assert conn.execute(
        "SELECT COUNT(*) FROM scheduled_tasks WHERE kind = 'cleanup_restore'"
    ).fetchone() == (1,), "expected a single seeded restore cleanup task"
    for pragma, expected in (
        ("PRAGMA quick_check", "ok"),
        ("PRAGMA integrity_check", "ok"),
    ):
        result = conn.execute(pragma).fetchall()
        assert result == [(expected,)], f"{pragma}: {result}"
    fk = conn.execute("PRAGMA foreign_key_check").fetchall()
    assert not fk, f"foreign_key_check violations: {fk}"
    applied = conn.execute(
        "SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1"
    ).fetchone()[0]
    assert applied == expected_migrations, (
        f"applied migrations {applied} != shipped {expected_migrations}"
    )
    expected_counts = {}
    for line in Path(snapshot_path).read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        kind = line.split("|", 1)[0]
        expected_counts[kind] = expected_counts.get(kind, 0) + 1
    actual_counts = {}
    for (kind,) in conn.execute(
        "SELECT type FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' "
        "AND name != '_sqlx_migrations'"
    ).fetchall():
        actual_counts[kind] = actual_counts.get(kind, 0) + 1
    assert actual_counts == expected_counts, (
        f"schema object counts differ: restored={actual_counts} expected={expected_counts}"
    )
    admin = conn.execute(
        "SELECT display_name FROM users WHERE username = 'drill-admin'"
    ).fetchone()
    assert admin and admin[0] == "Drill Admin", f"admin row missing: {admin}"
    libs = conn.execute("SELECT name FROM libraries ORDER BY name").fetchall()
    assert [name for (name,) in libs] == ["Drill Movies"], f"libraries: {libs}"
finally:
    conn.close()

backup = sqlite3.connect(f"file:{backup_path}?mode=ro", uri=True)
live = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
try:
    for table in core_tables:
        expected = backup.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
        actual = live.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
        assert actual == expected, f"{table}: restored {actual} != backup {expected}"
finally:
    backup.close()
    live.close()

print(
    f"  OK    restored DB valid: quick_check=ok, integrity_check=ok, "
    f"fk_check=empty, migrations={applied}, schema objects={sum(actual_counts.values())}, "
    f"{len(core_tables)} core table counts match backup"
)
PY

mv "$WORK/mariner.db.restore" "$WORK/previous-state"
mkdir "$WORK/mariner.db.restore"
for name in request previous pending; do
  echo "operator data" > "$WORK/mariner.db.restore/$name"
done
start_server
stop_server
for name in request previous pending; do
  grep -Fxq "operator data" "$WORK/mariner.db.restore/$name"
done
mv "$WORK/mariner.db.restore" "$WORK/operator-files"
echo "  OK    startup preserved unrelated files in an unowned directory"

# Even after quarantine, neither an absent DB nor an empty placeholder
# should bootstrap a fresh installation.
mv "$WORK/mariner.db" "$WORK/recovered.db"
printf '%s\n' "$BACKUP_FILE" > "$WORK/backups/restore.pending"
for mode in missing missing empty; do
  python3 - "$BINARY" "$CONFIG" "$WORK" "$mode" <<'PY'
import os, subprocess, sys
binary, config, work, mode = sys.argv[1:]
db = work + "/mariner.db"
if mode == "empty":
    open(db, "xb").close()
env = dict(os.environ, PATH=work + "/bin:" + os.environ["PATH"])
result = subprocess.run([binary, config], cwd=work, env=env, timeout=10,
                        capture_output=True, text=True)
assert result.returncode != 0 and "live database is missing" in result.stdout + result.stderr, result
if mode == "empty":
    assert os.path.getsize(db) == 0, "empty placeholder initialized"
else:
    assert not os.path.exists(db), "unexpected new installation"
PY
done
echo "  OK    missing and empty databases blocked fresh setup across three boots"
echo "  PASS  backup create -> restore verification passed"
