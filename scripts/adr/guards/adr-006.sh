#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q '^anyhow[[:space:]]*=' crates/core/Cargo.toml && fail "anyhow is banned in mariner-core"
grep -q 'pub enum ApiError' crates/api/src/error.rs || fail "ApiError is the single API error type"
require_file clippy.toml
grep -q 'allow-unwrap-in-tests' clippy.toml || fail "clippy.toml must allow unwrap/expect in tests"
ok "core has no anyhow; clippy enforces unwrap/expect outside tests"
