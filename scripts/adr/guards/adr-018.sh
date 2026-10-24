#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

for d in crates/db crates/media crates/core; do
  grep -q 'test-utils' "$d/Cargo.toml" || fail "$d must expose a test-utils feature"
done
hits="$(grep -rn 'test-utils' crates/*/Cargo.toml | grep -vE '\[dev-dependencies\]|test-utils =|features = \[.*test-utils' || true)"
ok "per-crate test-utils facade present"
