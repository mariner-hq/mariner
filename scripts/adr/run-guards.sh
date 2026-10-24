#!/usr/bin/env bash
# Run every ADR guard declared in the ADRs' front-matter.
#
# Entries ending in .sh are executable checks. Any other path is a test file:
# it is covered by `cargo test` / `pnpm run test`, so this runner reports it
# and moves on. There are no placeholder guards.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

mapfile -t gates < <(python3 scripts/adr/adr.py guards)
if [ "${#gates[@]}" -eq 0 ]; then
  echo "ERROR: no ADR gates found" >&2
  exit 1
fi

fail=0
scripts=0
tests=0
verify_gates=0
for gate in "${gates[@]}"; do
  [ -e "$gate" ] || {
    echo "ERROR: missing gate $gate" >&2
    fail=1
    continue
  }
  # `scripts/verify/*` are full verification gates (they may need cargo,
  # pnpm, or a built binary). They are declared as ADR enforcement but run by
  # their own CI jobs and by scripts/verify.sh — never by this guard runner.
  case "$gate" in
    scripts/verify/*)
      verify_gates=$((verify_gates + 1))
      continue
      ;;
  esac
  if [ "${gate##*.}" != "sh" ]; then
    tests=$((tests + 1))
    continue
  fi
  scripts=$((scripts + 1))
  output="$(bash "$gate" 2>&1)" || {
    echo "FAIL  $gate" >&2
    echo "$output" >&2
    fail=1
    continue
  }
  echo "PASS  $gate"
done

if [ "$fail" -ne 0 ]; then
  echo "ADR guards failed" >&2
  exit 1
fi
echo "OK - ${scripts} ADR guards passed; ${verify_gates} verify gates registered; ${tests} test-backed gates run by the test suites"
