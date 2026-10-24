#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
command -v cargo-llvm-cov >/dev/null 2>&1 || {
  echo "ERROR: cargo-llvm-cov is required (cargo install cargo-llvm-cov --locked)" >&2
  exit 1
}
# Baselines from 2026-10-24: regions 86.07, functions 79.90, lines 87.10.
# Coverage instrumentation distorts wall-clock assertions: the storage-probe
# concurrency test is a timing gate, not a coverage target. It still runs
# un-instrumented in `rust-test`; skip it here so this job measures coverage,
# not scheduler and instrumentation noise.
cargo llvm-cov --workspace \
  --fail-under-regions 84 \
  --fail-under-functions 77 \
  --fail-under-lines 85 \
  -- --skip storage_probe_does_not_stall_concurrent_requests
