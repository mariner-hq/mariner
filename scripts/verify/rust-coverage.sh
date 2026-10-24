#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
command -v cargo-llvm-cov >/dev/null 2>&1 || {
  echo "ERROR: cargo-llvm-cov is required (cargo install cargo-llvm-cov --locked)" >&2
  exit 1
}
# Baselines from 2026-10-24: regions 86.04, functions 79.87, lines 87.08.
cargo llvm-cov --workspace \
  --fail-under-regions 84 \
  --fail-under-functions 77 \
  --fail-under-lines 85
