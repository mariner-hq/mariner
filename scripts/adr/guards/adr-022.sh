#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(rust_grep 'mariner_db::' crates/api/src)"
[ -z "$hits" ] || fail "API handlers reach the db crate directly; move logic into a service:$'\n'$hits"
ok "handlers call services, never repositories directly"
