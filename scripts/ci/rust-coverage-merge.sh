#!/usr/bin/env bash
# Merge every shard's profraw and enforce the coverage gate.
#
# Inputs, prepared by the CI job:
#   - the nextest archive (binaries + binaries-metadata.json)
#   - every shard's *.profraw downloaded into a staging dir (arg 2)
#
# `cargo llvm-cov report --nextest-archive-file` reads the archive metadata and
# looks for the binaries under target/llvm-cov-target/target/<profile>/ (the
# archive entries are rooted at `target/`), so extract them there first.
set -euo pipefail
archive="${1:?usage: rust-coverage-merge.sh <archive> [profraw-dir]}"
profraw_dir="${2:-}"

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

# The extraction can clear the coverage dir; copy the shard profiles in after
# it, from the staging directory the CI downloads them into.
if [ -n "$profraw_dir" ]; then
  cp "$profraw_dir"/*.profraw "$coverage_dir"/
fi

# cargo-llvm-cov's object walker skips binaries under a build-script OUT_DIR,
# and the nextest archive can place the `api`/`api_black_box` test binaries
# there. Copy them into deps/ so the walker finds them by package hash; the
# build/ copies stay skipped. (--object is not available on `report` in the
# pinned cargo-llvm-cov 0.9.1.)
metadata="$coverage_dir/target/nextest/binaries-metadata.json"
if [ -f "$metadata" ]; then
  deps_dir="$coverage_dir/target/debug/deps"
  mkdir -p "$deps_dir"
  while IFS=$'\t' read -r src name; do
    [ -n "$src" ] && [ -f "$src" ] && cp -f "$src" "$deps_dir/$name"
  done < <(python3 - "$metadata" "$coverage_dir" <<'PY'
import json
import sys
from pathlib import Path

metadata, coverage = sys.argv[1], sys.argv[2]
data = json.loads(Path(metadata).read_text())
target = data["rust-build-meta"].get("target-directory", "")
for binary in data.get("rust-binaries", {}).values():
    path = binary.get("binary-path")
    if not path or not target or not path.startswith(target):
        continue
    relative = path[len(target):].lstrip("/")
    if "/build/" in relative:
        print(f"{coverage}/target/{relative}\t{Path(relative).name}")
PY
  )
fi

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
