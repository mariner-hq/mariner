#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file migrations
hits="$(grep -rnE '^(diesel|sea-orm)[[:space:]]*=' Cargo.toml crates/*/Cargo.toml || true)"
[ -z "$hits" ] || fail "ORMs are banned:$'\n'$hits"
hits="$(rust_grep 'sqlx::(query|query_as|query_scalar)!' crates)"
[ -z "$hits" ] || fail "compile-time query macros are banned (runtime sqlx queries only):$'\n'$hits"
ok "SQLite via sqlx, migrations present, no ORM"
