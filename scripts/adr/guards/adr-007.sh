#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file LICENSE-MIT
require_file LICENSE-APACHE
grep -q 'license = "MIT OR Apache-2.0"' Cargo.toml || fail "workspace license must be dual MIT/Apache-2.0"
for d in crates/*/Cargo.toml; do
  grep -q 'license.workspace = true' "$d" || fail "$d must inherit the workspace license"
done
ok "dual-license files and workspace inheritance"
