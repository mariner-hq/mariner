#!/usr/bin/env bash
# Build the instrumented nextest archive the coverage shards execute.
#
# CI-only: the local gate remains scripts/verify/rust-coverage.sh (one process,
# full suite). The archive embeds the instrumented test binaries and nextest's
# `binaries-metadata.json`, which `cargo llvm-cov report --nextest-archive-file`
# uses in the merge job.
set -euo pipefail
archive="${1:?usage: rust-coverage-archive.sh <archive>}"

command -v cargo-llvm-cov >/dev/null 2>&1 || {
  echo "ERROR: cargo-llvm-cov is required (cargo install cargo-llvm-cov --locked)" >&2
  exit 1
}
command -v cargo-nextest >/dev/null 2>&1 || {
  echo "ERROR: cargo-nextest is required (cargo install cargo-nextest --locked)" >&2
  exit 1
}

cargo llvm-cov nextest-archive --workspace --archive-file "$archive"
