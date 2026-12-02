#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q 'channel = "stable"' rust-toolchain.toml || fail "rust-toolchain.toml must pin the stable channel"
[ "$(find crates -name rust-toolchain.toml | wc -l)" -eq 0 ] || fail "per-crate toolchain files are banned"
hits="$(rust_grep '#!\[feature\(' crates)"
[ -z "$hits" ] || fail "nightly feature gates found:$'\n'$hits"

grep -qx 'edition = "2024"' Cargo.toml || fail "[workspace.package] must declare edition = \"2024\""
not_inheriting="$(find crates -name Cargo.toml -exec grep -Lx 'edition\.workspace = true' {} + || true)"
[ -z "$not_inheriting" ] || fail "crates must inherit the workspace edition (edition.workspace = true):$'\n'$not_inheriting"

ok "stable toolchain, no nightly feature gates, edition 2024 inherited by every crate"
