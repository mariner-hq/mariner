#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rnE '^(actix-web|actix-rt|rocket)[[:space:]]*=' Cargo.toml crates/*/Cargo.toml || true)"
[ -z "$hits" ] || fail "non-Axum web frameworks are banned:$'\n'$hits"
grep -q '^axum[[:space:]]*=' Cargo.toml || fail "axum must be a workspace dependency"
ok "Axum is the only web framework"
