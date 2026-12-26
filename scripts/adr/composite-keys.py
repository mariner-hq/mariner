"""Verify ADR-030 against SQLite's actual PK ordinals, including WITHOUT ROWID."""
import sqlite3
from pathlib import Path


def keys(db, prefix=""):
    tables = db.execute(
        "SELECT name FROM pragma_table_list WHERE type='table' AND name NOT GLOB 'sqlite_*'"
    )
    found = set()
    for (table,) in tables:
        columns = [row[0] for row in db.execute(
            "SELECT name FROM pragma_table_info(?) WHERE pk > 0 ORDER BY pk", (table,)
        )]
        if not columns:
            raise SystemExit(f"ERROR: {prefix}{table} has no primary key")
        if len(columns) > 1:
            found.add(f"{prefix}{table}({','.join(columns)})")
    return found


def check(found, registered):
    errors = [f"unregistered composite key: {key}" for key in sorted(found - registered)]
    errors += [f"stale composite registration: {key}" for key in sorted(registered - found)]
    if errors:
        raise SystemExit("\n".join(f"ERROR: {error}" for error in errors))


def regression_tests():
    # Quoted columns, opposite declaration order, and a table option defeat
    # simple regexes. An unrelated table must not inherit another's exception.
    with sqlite3.connect(":memory:") as db:
        db.execute('CREATE TABLE pair (a TEXT, b TEXT, PRIMARY KEY ("b", a)) WITHOUT ROWID')
        found = keys(db)
        check(found, {"pair(b,a)"})
        for invalid in [set(), {"pair(a,b)"}, {"other(b,a)"}, {"pair(b,a)", "stale(a,b)"}]:
            try:
                check(found, invalid)
            except SystemExit:
                continue
            raise AssertionError(f"accepted invalid composite registry: {invalid}")


if __name__ == "__main__":
    regression_tests()
    adr = Path(".agents/decisions/030-uuid-identifiers-everywhere.md").read_text()
    registry = adr.split("```composite-keys\n", 1)[1].split("```", 1)[0].splitlines()
    if len(set(registry)) != len(registry):
        raise SystemExit("ERROR: duplicate composite registration")
    actual = set()
    for directory, prefix in [("migrations", ""), ("migrations/events", "events.")]:
        with sqlite3.connect(":memory:") as db:
            for path in sorted(Path(directory).glob("*.sql")):
                db.executescript(path.read_text())
            actual.update(keys(db, prefix))
    check(actual, set(registry))
