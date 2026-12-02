#!/usr/bin/env bash
# Execute one shard of the instrumented nextest archive.
#
# `--no-report` is deliberate: the shard contributes profraw, not a report.
# The merge job (scripts/ci/rust-coverage-merge.sh) produces the gate.
set -euo pipefail
archive="${1:?usage: rust-coverage-shard.sh <archive> <index> <total>}"
index="${2:?usage: rust-coverage-shard.sh <archive> <index> <total>}"
total="${3:?usage: rust-coverage-shard.sh <archive> <index> <total>}"

# Absolute: some tests change the working directory, and a relative
# LLVM_PROFILE_FILE would scatter profraw outside the uploaded target dir.
# nextest also requires the extraction destination to exist before it runs.
export CARGO_LLVM_COV_TARGET_DIR="$PWD/target/llvm-cov-target"
mkdir -p "$CARGO_LLVM_COV_TARGET_DIR"

cargo llvm-cov nextest --archive-file "$archive" \
  --no-report \
  --no-fail-fast \
  --extract-overwrite \
  --partition "count:${index}/${total}"
