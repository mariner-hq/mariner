#!/usr/bin/env bash
# Exercise the failure paths of the migration guards in throwaway sandboxes.
# Covers both the main and events migration sets: missing ledgers/snapshots,
# edited migrations, unrecorded .sql files, and schema drift.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

fail() {
  echo "ERROR: $*" >&2
  exit 1
}

new_sandbox() {
  local name="$1"
  local dir="$TMP/$name"
  mkdir -p "$dir/scripts/schema"
  cp -R "$ROOT/migrations" "$dir/migrations"
  cp "$ROOT/scripts/check-migrations-append-only.sh" \
     "$ROOT/scripts/check-migration-schema.sh" \
     "$dir/scripts/"
  cp "$ROOT/scripts/schema/applied.schema" \
     "$ROOT/scripts/schema/events-applied.schema" \
     "$dir/scripts/schema/"
  printf '%s\n' "$dir"
}

expect_failure() {
  local label="$1"
  local expected="$2"
  shift 2
  local output
  local status=0
  output="$("$@" 2>&1)" || status=$?
  if [ "$status" -eq 0 ]; then
    fail "$label: expected failure, but command succeeded"
  fi
  case "$output" in
    *"$expected"*) ;;
    *)
      printf -- '--- output for %s ---\n%s\n' "$label" "$output" >&2
      fail "$label: expected message containing: $expected"
      ;;
  esac
}

# Baseline sandbox passes both guards (proves the fixture itself is sound).
sandbox="$(new_sandbox baseline)"
bash "$sandbox/scripts/check-migrations-append-only.sh" >/dev/null
bash "$sandbox/scripts/check-migration-schema.sh" >/dev/null

# Missing events ledger.
sandbox="$(new_sandbox missing-events-manifest)"
rm "$sandbox/migrations/events/shipped.sha256"
expect_failure \
  "missing events manifest" \
  "missing migrations/events/shipped.sha256" \
  bash "$sandbox/scripts/check-migrations-append-only.sh"

# Edited events migration.
sandbox="$(new_sandbox edited-events-migration)"
printf '\n-- edited\n' >> "$sandbox/migrations/events/20261218000001_activity_feed.sql"
expect_failure \
  "edited events migration" \
  "shipped migration was modified in place: migrations/events/20261218000001_activity_feed.sql" \
  bash "$sandbox/scripts/check-migrations-append-only.sh"

# Unrecorded events migration.
sandbox="$(new_sandbox unrecorded-events-migration)"
printf 'CREATE TABLE extra (id TEXT);\n' > "$sandbox/migrations/events/20261219000001_extra.sql"
expect_failure \
  "unrecorded events migration" \
  "unrecorded migration file(s): migrations/events/20261219000001_extra.sql" \
  bash "$sandbox/scripts/check-migrations-append-only.sh"

# Edited main migration.
sandbox="$(new_sandbox edited-main-migration)"
printf '\n-- edited\n' >> "$sandbox/migrations/20260725000001_libraries.sql"
expect_failure \
  "edited main migration" \
  "shipped migration was modified in place: migrations/20260725000001_libraries.sql" \
  bash "$sandbox/scripts/check-migrations-append-only.sh"

# Unrecorded main migration.
sandbox="$(new_sandbox unrecorded-main-migration)"
printf 'CREATE TABLE extra (id TEXT);\n' > "$sandbox/migrations/20261219000001_extra.sql"
expect_failure \
  "unrecorded main migration" \
  "unrecorded migration file(s): migrations/20261219000001_extra.sql" \
  bash "$sandbox/scripts/check-migrations-append-only.sh"

# Missing events schema snapshot.
sandbox="$(new_sandbox missing-events-snapshot)"
rm "$sandbox/scripts/schema/events-applied.schema"
expect_failure \
  "missing events snapshot" \
  "missing scripts/schema/events-applied.schema; run with --update" \
  bash "$sandbox/scripts/check-migration-schema.sh"

# Events schema drift.
sandbox="$(new_sandbox events-schema-drift)"
printf '\nALTER TABLE activity_feed ADD COLUMN extra TEXT;\n' \
  >> "$sandbox/migrations/events/20261218000001_activity_feed.sql"
expect_failure \
  "events schema drift" \
  "schema drift for migrations/events" \
  bash "$sandbox/scripts/check-migration-schema.sh"

echo "OK - migration guard failure paths are covered"
