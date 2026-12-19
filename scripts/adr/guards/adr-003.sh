#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file migrations
require_file migrations/events

hits="$(grep -rnE '^(diesel|sea-orm)[[:space:]]*=' Cargo.toml crates/*/Cargo.toml || true)"
[ -z "$hits" ] || fail "ORMs are banned:
$hits"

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

# Production model SQL is uniformly macro-checked (ADR-003). Runtime
# `sqlx::query*` calls are banned in non-test model files; dynamic SQL there
# goes through `QueryBuilder`, which the macro compiler cannot express.
# `rust_grep` strips everything from the first `#[cfg(test)]` line onward and
# skips `tests.rs` and `tests/` directories, so test-only SQL is excluded.
# The pattern bans both fully-qualified and directly-imported runtime
# constructors, including `_with`, `_unchecked`, and `_file` variants, while
# leaving `sqlx::query*!` macros (which have `!` before `(`) allowed.
runtime_queries="$(rust_grep 'sqlx::query(_as|_scalar)?(_with|_unchecked|_file)?(_result)?(\(|::<)|(^|[^A-Za-z0-9_])(query|query_as|query_scalar)(_with|_unchecked|_file)?(_result)?(\(|::<)' crates/db/src/models)"
if [ -n "$runtime_queries" ]; then
  fail "raw runtime sqlx::query* calls in production models; use sqlx::query*! macros or QueryBuilder:
$runtime_queries"
fi

ok "SQLite via sqlx, migrations present, no ORM, ${queries} macro-checked queries cached"
