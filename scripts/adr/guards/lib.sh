#!/usr/bin/env bash
# Shared helpers for the ADR guards. Every guard sources this file.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"

fail() {
  echo "ERROR: $*" >&2
  exit 1
}

ok() {
  echo "OK - $*"
}

# Print lines matching PATTERN from Rust production code (tests are appended
# at the end of every source file in this repo, so everything from the first
# `#[cfg(test)]` line onward is stripped).
rust_grep() {
  local pattern="$1"
  shift
  local hits=""
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    local found
    found="$(sed '/^[[:space:]]*#!\?\[cfg(test)\]/,$d' "$file" | grep -nE "$pattern" | awk -v f="$file" '{print f ":" $0}' || true)"
    if [ -n "$found" ]; then
      hits+="${file}:${found}"$'\n'
    fi
  done < <(find "$@" -name '*.rs' -not -path '*/target/*' -not -name 'tests.rs' -not -name 'test_support.rs' -not -path '*/tests/*' 2>/dev/null)
  printf '%s' "$hits"
}

# Same, restricted to TypeScript/TSX production code (test files excluded).
web_grep() {
  local pattern="$1"
  shift
  grep -rnE "$pattern" "$@" \
    --include='*.ts' --include='*.tsx' 2>/dev/null \
    | grep -vE '(^|/)(__tests__|test|tests|mocks?)(/|\.)|\.test\.' || true
}

# Glob helper: every workspace Rust crate directory.
rust_crates() {
  find crates -mindepth 1 -maxdepth 1 -type d
}

require_file() {
  [ -e "$1" ] || fail "missing required file: $1"
}
