#!/usr/bin/env bash
# Merge every shard's profraw and enforce the coverage gate.
#
# Inputs, prepared by the CI job:
#   - the nextest archive (binaries + binaries-metadata.json)
#   - every shard's *.profraw already downloaded into target/llvm-cov-target/
#
# `cargo llvm-cov report --nextest-archive-file` reads the archive metadata and
# looks for the binaries under target/llvm-cov-target/target/<profile>/ (the
# archive entries are rooted at `target/`), so extract them there first.
set -euo pipefail
archive="${1:?usage: rust-coverage-merge.sh <archive>}"

# Keep in sync with scripts/verify/rust-coverage.sh. Anchor on the crate path,
# never the workspace directory (CI checks out under a different absolute path).
IGNORE='(^|/)crates/(mariner|mariner-bench|mariner-chaos)/'
MIN_REGIONS=84
MIN_FUNCTIONS=77
MIN_LINES=85

# Absolute so it matches the shards' LLVM_PROFILE_FILE and survives any test
# that changes the working directory.
export CARGO_LLVM_COV_TARGET_DIR="$PWD/target/llvm-cov-target"
coverage_dir="$CARGO_LLVM_COV_TARGET_DIR"
mkdir -p "$coverage_dir"

cargo nextest run --archive-file "$archive" --no-run --extract-to "$coverage_dir" --extract-overwrite

REPORT="$coverage_dir/merged-report.txt"
cargo llvm-cov report \
  --nextest-archive-file "$archive" \
  --ignore-filename-regex "$IGNORE" \
  --fail-under-regions "$MIN_REGIONS" \
  --fail-under-functions "$MIN_FUNCTIONS" \
  --fail-under-lines "$MIN_LINES" | tee "$REPORT"

if ! grep -q '^TOTAL' "$REPORT"; then
  echo "ERROR: the merged coverage report produced no TOTAL line" >&2
  exit 1
fi
