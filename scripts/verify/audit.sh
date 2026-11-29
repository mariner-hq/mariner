#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
command -v cargo-audit >/dev/null 2>&1 || {
  echo "ERROR: cargo-audit is required (cargo install cargo-audit --locked)" >&2
  exit 1
}
cargo audit
