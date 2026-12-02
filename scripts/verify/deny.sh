#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
command -v cargo-deny >/dev/null 2>&1 || {
  echo "ERROR: cargo-deny is required (cargo install cargo-deny --locked)" >&2
  exit 1
}
cargo deny check
