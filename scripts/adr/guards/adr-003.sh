#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file migrations
require_file migrations/events

hits="$(grep -rnE '^(diesel|sea-orm)[[:space:]]*=' Cargo.toml crates/*/Cargo.toml || true)"
[ -z "$hits" ] || fail "ORMs are banned:$'\n'$hits"

# Static queries are compile-time checked through the checked-in `.sqlx`
# metadata; if that metadata is absent the macros cannot build, so the slice
# silently regresses to runtime-only SQL.
[ -d .sqlx ] || fail ".sqlx/ is missing; run 'cargo sqlx prepare --workspace' and commit it"
queries="$(find .sqlx -maxdepth 1 -name 'query-*.json' | wc -l | tr -d ' ')"
[ "$queries" -gt 0 ] || fail ".sqlx/ has no query metadata; convert at least one static query to sqlx::query! / query_as!"

# Offline compilation must be the default for every build in this repo,
# otherwise CI compiles against a live database or fails without one.
grep -q 'SQLX_OFFLINE' .cargo/config.toml 2>/dev/null \
  || fail ".cargo/config.toml must set SQLX_OFFLINE=true (ADR-003)"

# The macro-checked slice must stay macro-checked: the static find/list/count
# queries in these modules may not regress to runtime `query_as`/`query`.
for file in \
  crates/db/src/models/library/repo.rs \
  crates/db/src/models/media_item/repo/crud.rs \
  crates/db/src/models/user/repo.rs; do
  rust_grep 'sqlx::query(_as|_scalar)?!\(' "$file" | grep -q . \
    || fail "$file no longer uses a compile-time checked sqlx query macro"
done

ok "SQLite via sqlx, migrations present, no ORM, ${queries} macro-checked queries cached"
