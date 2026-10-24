#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q 'channel = "stable"' rust-toolchain.toml || fail "rust-toolchain.toml must pin the stable channel"
[ "$(find crates -name rust-toolchain.toml | wc -l)" -eq 0 ] || fail "per-crate toolchain files are banned"
hits="$(rust_grep '#!\[feature\(' crates)"
[ -z "$hits" ] || fail "nightly feature gates found:$'\n'$hits"
ok "stable toolchain, no nightly feature gates"
