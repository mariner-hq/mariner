#!/usr/bin/env bash
# Schema drift guard for the consolidated 0.1.0 migration baseline (MAR-131).
#
# Applies migrations/*.sql (in filename/version order) to a fresh in-memory
# SQLite database, then compares a normalized sqlite_master dump with the
# frozen snapshot in scripts/schema/0.1.0.schema.
#
# The normalization strips SQL comments and compares SQL tokens, so
# whitespace/formatting changes in the baseline do not trip the guard while
# any semantic schema change (table, column, constraint, index, trigger, FTS5
# object) does.
#
# Usage:
#   bash scripts/check-migration-schema.sh            # verify (CI/local)
#   bash scripts/check-migration-schema.sh --update   # rewrite the snapshot
#
# This script is intentionally standalone; run it from the repo root or via
# its path. It needs only python3 (with SQLite FTS5, as the test suite does).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

UPDATE=0
case "${1:-}" in
  --update) UPDATE=1 ;;
  "") ;;
  *) echo "usage: $0 [--update]" >&2; exit 2 ;;
esac

UPDATE="$UPDATE" python3 - <<'PY'
import os
import sqlite3
import sys
from pathlib import Path

ROOT = Path.cwd()
MIGRATIONS = sorted((ROOT / "migrations").glob("*.sql"))
SNAPSHOT = ROOT / "scripts" / "schema" / "0.1.0.schema"

HEADER = """# Mariner 0.1.0 schema -- normalized sqlite_master snapshot.
#
# This file is the frozen record of the schema produced by the pre-0.1.0
# incremental migrations (80 files, retired 2026-11-29, MAR-131). It is not a
# migration and is never applied. scripts/check-migration-schema.sh applies
# migrations/*.sql to a fresh database and compares the result with this file.
#
# Format: type|name|tokens  (SQL comments, whitespace and plain identifier
# quoting normalised).
# Regenerate only when the schema is changed on purpose:
#   bash scripts/check-migration-schema.sh --update
"""


def strip_comments(sql: str) -> str:
    """Remove -- and /* */ comments without touching quoted text."""
    out = []
    i, n, quote = 0, len(sql), None
    while i < n:
        ch = sql[i]
        if quote:
            out.append(ch)
            if ch == quote:
                if i + 1 < n and sql[i + 1] == quote:
                    out.append(sql[i + 1])
                    i += 2
                    continue
                quote = None
            i += 1
            continue
        if ch in ("'", '"', "`"):
            quote = ch
            out.append(ch)
            i += 1
            continue
        if ch == "-" and i + 1 < n and sql[i + 1] == "-":
            i = sql.find("\n", i)
            if i == -1:
                break
            continue
        if ch == "/" and i + 1 < n and sql[i + 1] == "*":
            end = sql.find("*/", i + 2)
            i = n if end == -1 else end + 2
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def tokens(sql: str) -> str:
    """Tokenize SQL so formatting is irrelevant but semantics are not."""
    sql = strip_comments(sql)
    out = []
    i, n = 0, len(sql)
    while i < n:
        ch = sql[i]
        if ch.isspace():
            i += 1
            continue
        if ch in ("'", '"', "`"):
            quote, j = ch, i + 1
            while j < n:
                if sql[j] == quote:
                    if j + 1 < n and sql[j + 1] == quote:
                        j += 2
                        continue
                    j += 1
                    break
                j += 1
            token = sql[i:j]
            # SQLite stores rebuilt tables with a quoted name (`"backups"`);
            # quoting a plain identifier is not a schema change.
            if quote == '"' and len(token) > 2:
                bare = token[1:-1]
                if bare.replace("_", "").isalnum() and not bare[0].isdigit():
                    token = bare
            out.append(token)
            i = j
            continue
        if ch.isalnum() or ch in "_$":
            j = i + 1
            while j < n and (sql[j].isalnum() or sql[j] in "_$"):
                j += 1
            out.append(sql[i:j])
            i = j
            continue
        out.append(ch)
        i += 1
    return " ".join(out)


def canonical_schema(db: sqlite3.Connection):
    rows = db.execute(
        "SELECT type, name, tbl_name, sql FROM sqlite_master "
        "WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name"
    ).fetchall()
    return [f"{kind}|{name}|{tokens(sql)}" for kind, name, _, sql in rows]


if not MIGRATIONS:
    sys.exit("ERROR: no .sql files found under migrations/")

db = sqlite3.connect(":memory:")
for migration in MIGRATIONS:
    try:
        db.executescript(migration.read_text())
    except sqlite3.Error as exc:
        sys.exit(f"ERROR: {migration.name}: {exc}")

actual = canonical_schema(db)
counts = {}
for line in actual:
    counts[line.split("|", 1)[0]] = counts.get(line.split("|", 1)[0], 0) + 1
summary = ", ".join(
    f"{label}={counts.get(kind, 0)}"
    for kind, label in (
        ("table", "tables"),
        ("index", "indexes"),
        ("trigger", "triggers"),
        ("view", "views"),
    )
)

if os.environ.get("UPDATE") == "1":
    SNAPSHOT.parent.mkdir(parents=True, exist_ok=True)
    SNAPSHOT.write_text(HEADER + "\n".join(actual) + "\n")
    print(f"updated {SNAPSHOT.relative_to(ROOT)} ({summary})")
    sys.exit(0)

if not SNAPSHOT.exists():
    sys.exit(f"ERROR: missing {SNAPSHOT.relative_to(ROOT)}; run with --update")

expected = [
    line
    for line in SNAPSHOT.read_text().splitlines()
    if line.strip() and not line.startswith("#")
]

if actual != expected:
    import difflib

    diff = difflib.unified_diff(
        expected,
        actual,
        fromfile="scripts/schema/0.1.0.schema (frozen)",
        tofile="migrations/*.sql (applied)",
        lineterm="",
    )
    sys.stderr.write("\n".join(diff) + "\n")
    sys.exit(
        "ERROR: migration baseline diverges from the frozen 0.1.0 schema "
        "(see diff above). If the change is intentional, run "
        "`bash scripts/check-migration-schema.sh --update` and commit both files."
    )

print(f"OK - migration baseline matches the 0.1.0 schema ({summary})")
PY
