#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q '^\[workspace\]' Cargo.toml || fail "Cargo.toml must define a workspace"
require_file crates/mariner/src/main.rs
[ "$(grep -rl '\[\[bin\]\]' crates --include='Cargo.toml' | wc -l)" -eq 0 ] || fail "explicit [[bin]] targets are banned; only src/main.rs and src/bin may define binaries"
grep -q -- '--bin mariner' scripts/release.sh || fail "release.sh must ship --bin mariner"
ok "workspace with a single shipping binary"
