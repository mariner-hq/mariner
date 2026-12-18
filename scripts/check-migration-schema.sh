#!/usr/bin/env bash
# Schema drift guard for the applied migration sets.
#
# Applies each migration set in filename/version order to a fresh in-memory
# SQLite database, then compares a normalized sqlite_master dump with the
# checked-in snapshot:
#   migrations/*.sql          -> scripts/schema/applied.schema
#   migrations/events/*.sql   -> scripts/schema/events-applied.schema
#
# The normalization strips SQL comments and compares SQL tokens, so
# whitespace/formatting changes do not trip the guard while any semantic
# schema change (table, column, constraint, index, trigger, FTS5 object) does.
#
# Usage:
#   bash scripts/check-migration-schema.sh            # verify (CI/local)
#   bash scripts/check-migration-schema.sh --update   # rewrite the snapshots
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

HEADER = """# Mariner applied schema -- normalized sqlite_master snapshot.
#
# The expected schema after applying every migrations/*.sql in order. The
# 0.1.0 baseline was consolidated from the pre-0.1.0 incremental history;
# this file tracks the current cumulative schema and is updated only for
# intentional changes.
#
# Format: type|name|tokens  (SQL comments, whitespace and plain identifier
# quoting normalised).
# Regenerate only when the schema is changed on purpose:
#   bash scripts/check-migration-schema.sh --update
"""

EVENTS_HEADER = """# Mariner events sidecar schema -- normalized sqlite_master snapshot.
#
# The expected schema after applying every migrations/events/*.sql in order.
# The events database is disposable: pre-ledger files are rejected at boot and
# must be deleted rather than upgraded.
#
# Format: type|name|tokens  (SQL comments, whitespace and plain identifier
# quoting normalised).
# Regenerate only when the schema is changed on purpose:
#   bash scripts/check-migration-schema.sh --update
"""

SETS = [
    (
        ROOT / "migrations",
        ROOT / "scripts" / "schema" / "applied.schema",
        HEADER,
    ),
    (
        ROOT / "migrations" / "events",
        ROOT / "scripts" / "schema" / "events-applied.schema",
        EVENTS_HEADER,
    ),
]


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


def build_schema(migrations_dir: Path):
    migrations = sorted(migrations_dir.glob("*.sql"))
    if not migrations:
        sys.exit(f"ERROR: no .sql files found under {migrations_dir.relative_to(ROOT)}")
    db = sqlite3.connect(":memory:")
    for migration in migrations:
        try:
            db.executescript(migration.read_text())
        except sqlite3.Error as exc:
            sys.exit(f"ERROR: {migration.name}: {exc}")
    return canonical_schema(db)


for migrations_dir, snapshot, header in SETS:
    actual = build_schema(migrations_dir)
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
        snapshot.parent.mkdir(parents=True, exist_ok=True)
        snapshot.write_text(header + "\n".join(actual) + "\n")
        print(f"updated {snapshot.relative_to(ROOT)} ({summary})")
        continue

    if not snapshot.exists():
        sys.exit(f"ERROR: missing {snapshot.relative_to(ROOT)}; run with --update")

    expected = [
        line
        for line in snapshot.read_text().splitlines()
        if line.strip() and not line.startswith("#")
    ]

    if actual != expected:
        import difflib

        diff = "\n".join(
            difflib.unified_diff(
                expected,
                actual,
                fromfile=f"{snapshot.relative_to(ROOT)} (expected)",
                tofile=f"{migrations_dir.relative_to(ROOT)} (actual)",
                lineterm="",
            )
        )
        sys.exit(
            f"ERROR: schema drift for {migrations_dir.relative_to(ROOT)}:\n{diff}\n"
            "If the change is intended, run `bash scripts/check-migration-schema.sh --update` "
            "and commit the updated snapshot with the new migration."
        )

    print(f"OK - {migrations_dir.relative_to(ROOT)} schema matches {snapshot.relative_to(ROOT)} ({summary})")
PY
