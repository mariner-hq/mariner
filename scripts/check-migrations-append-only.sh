#!/usr/bin/env bash
# Shipped-migration hash + append-only guard (ADR-109).
#
# Each migration set has its own ledger: the main database under `migrations/`
# and the events sidecar under `migrations/events/`. Every shipped migration is
# immutable. SQLx stores each applied migration's checksum in `_sqlx_migrations`
# and refuses startup with VersionMismatch when the file changes, so a shipped
# migration is immutable: schema changes are appended as a new, higher-versioned
# migration.
#
# Usage:
#   bash scripts/check-migrations-append-only.sh              # verify (CI/local)
#   bash scripts/check-migrations-append-only.sh --record-new # append new files
#
# `--record-new` is deliberately append-only: it never rewrites an existing
# entry, and it refuses to run while any shipped file is modified or missing.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

MODE=check
case "${1:-}" in
  --record-new) MODE=record ;;
  "") ;;
  *) echo "usage: $0 [--record-new]" >&2; exit 2 ;;
esac

MODE="$MODE" python3 - <<'PY'
import hashlib
import os
import re
import sys
from pathlib import Path

ROOT = Path.cwd()
SETS = [ROOT / "migrations", ROOT / "migrations" / "events"]

FILENAME_RE = re.compile(r"^(?P<version>[0-9]{14})_(?P<description>[a-z0-9_]+)\.sql$")
LINE_RE = re.compile(r"^(?P<digest>[0-9a-f]{64})  (?P<name>[^/\\]+)$")


def fail(message: str) -> None:
    print(f"ERROR: {message}", file=sys.stderr)
    raise SystemExit(1)


def rel(path: Path) -> str:
    return str(path.relative_to(ROOT))


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def parse_manifest(migrations_dir: Path):
    manifest = migrations_dir / "shipped.sha256"
    if not manifest.is_file():
        fail(f"missing {rel(manifest)}; run with --record-new against a reviewed manifest")
    entries = []
    seen = set()
    versions = []
    for number, line in enumerate(manifest.read_text().splitlines(), start=1):
        if not line.strip() or line.startswith("#"):
            continue
        match = LINE_RE.match(line)
        if not match:
            fail(
                f"{rel(manifest)}:{number}: expected '<sha256>  <filename>', got {line!r}"
            )
        name = match.group("name")
        if not FILENAME_RE.match(name):
            fail(
                f"{rel(manifest)}:{number}: {name!r} is not a "
                "<YYYYMMDDHHMMSS>_<description>.sql filename"
            )
        if name in seen:
            fail(f"{rel(manifest)}:{number}: duplicate entry for {name}")
        seen.add(name)
        version = int(name.split("_", 1)[0])
        if versions and version <= versions[-1]:
            fail(
                f"{rel(manifest)}:{number}: entries must be in strictly increasing "
                f"version order ({name} follows version {versions[-1]})"
            )
        versions.append(version)
        entries.append((name, match.group("digest")))
    if not entries:
        fail(f"{rel(manifest)} has no recorded migrations")
    return entries


def verify_existing(migrations_dir: Path, entries) -> None:
    problems = []
    for name, expected in entries:
        path = migrations_dir / name
        if not path.is_file():
            problems.append(f"shipped migration is missing (deleted or renamed): {rel(path)}")
            continue
        actual = sha256(path)
        if actual != expected:
            problems.append(
                f"shipped migration was modified in place: {rel(path)}\n"
                f"  recorded {expected}\n"
                f"  actual   {actual}"
            )
    if problems:
        fail(
            "shipped migrations are immutable (ADR-109):\n  "
            + "\n  ".join(problems)
            + "\nRevert the edit and add a new, higher-versioned migration instead."
        )


for migrations_dir in SETS:
    label = rel(migrations_dir)
    entries = parse_manifest(migrations_dir)
    verify_existing(migrations_dir, entries)
    known = {name for name, _ in entries}
    actual_files = sorted(migrations_dir.glob("*.sql"))
    unrecorded = [path for path in actual_files if path.name not in known]

    if os.environ["MODE"] == "record":
        if not unrecorded:
            print(f"OK - {label}: no new migrations to record ({len(entries)} shipped)")
            continue
        last_version = int(entries[-1][0].split("_", 1)[0])
        seen_versions = {int(name.split("_", 1)[0]) for name, _ in entries}
        additions = []
        for path in sorted(unrecorded, key=lambda p: p.name):
            match = FILENAME_RE.match(path.name)
            if not match:
                fail(
                    f"new migration {path.name!r} must be named "
                    "<YYYYMMDDHHMMSS>_<description>.sql (lowercase letters, digits, underscores)"
                )
            version = int(match.group("version"))
            if version <= last_version or version in seen_versions:
                fail(
                    f"new migration {path.name} in {label} must use a version greater "
                    f"than the highest shipped version {last_version}; schema changes are appended"
                )
            last_version = version
            seen_versions.add(version)
            additions.append(f"{sha256(path)}  {path.name}")
        manifest = migrations_dir / "shipped.sha256"
        text = manifest.read_text()
        if not text.endswith("\n"):
            text += "\n"
        updated = text + "\n".join(additions) + "\n"
        temp_manifest = manifest.with_name(manifest.name + ".tmp")
        temp_manifest.write_text(updated)
        os.replace(temp_manifest, manifest)
        for line in additions:
            print(f"recorded {line}")
        print(f"OK - recorded {len(additions)} new migration(s) in {rel(manifest)}")
        continue

    if unrecorded:
        names = ", ".join(rel(path) for path in unrecorded)
        fail(
            f"unrecorded migration file(s): {names}\n"
            "If these are new, append them with "
            "`bash scripts/check-migrations-append-only.sh --record-new`."
        )

    print(
        f"OK - {label}: {len(entries)} shipped migrations match "
        f"{rel(migrations_dir / 'shipped.sha256')} (append-only)"
    )
PY
