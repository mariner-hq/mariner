#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
command -v cargo-llvm-cov >/dev/null 2>&1 || {
  echo "ERROR: cargo-llvm-cov is required (cargo install cargo-llvm-cov --locked)" >&2
  exit 1
}

# The gate measures testable library code. Binary wiring (crates/mariner), the
# bench harness, and the R5 chaos harness have no unit-test target (the chaos
# scenarios are #[ignore]d because they are a manual/scheduled tool), are ~0%
# covered by design, and would otherwise make the global percentage
# environment-dependent. Excluded paths are still reported in the per-file
# table; only the gate ignores them.
#
# Anchor on the crate path, never on the workspace directory: CI checks out under
# /home/runner/work/mariner/mariner, so a bare `/mariner/` pattern would exclude
# every file and report a zero-total table.
IGNORE='(^|/)crates/(mariner|mariner-bench|mariner-chaos)/'
MIN_REGIONS=84
MIN_FUNCTIONS=77
MIN_LINES=85

REPORT="$LOGS/rust-coverage.txt"
set +e
cargo llvm-cov --workspace --ignore-filename-regex "$IGNORE" \
  --fail-under-regions 84 \
  --fail-under-functions 77 \
  --fail-under-lines 85 | tee "$REPORT"
run_status=${PIPESTATUS[0]}
set -e

total="$(grep -E '^TOTAL' "$REPORT" | tail -1)"
if [ -z "$total" ]; then
  echo "ERROR: the coverage run produced no TOTAL line (tests or instrumentation failed);" >&2
  echo "       see $REPORT" >&2
  exit 1
fi

# TOTAL <lines total> <lines missed> <lines %> <funcs total> <funcs missed>
#       <funcs %> <regions total> <regions missed> <regions %> ...
# shellcheck disable=SC2034
read -r _ lines_total lines_missed lines_pct funcs_total funcs_missed funcs_pct \
  regions_total regions_missed regions_pct _rest <<<"$total"

# A report with no measured units means nothing was instrumented or the
# exclusion pattern swallowed the workspace: fail loudly instead of printing a
# table of dashes.
if [ "${lines_total//,/}" = "0" ] && [ "${funcs_total//,/}" = "0" ]; then
  echo "ERROR: the coverage report is empty (no instrumented units);" >&2
  echo "       check IGNORE='$IGNORE' against the paths in $REPORT" >&2
  exit 1
fi

# Percentages can carry thousands separators in the totals; strip both.
pct() {
  local value="${1%\%}"
  echo "${value//,/}"
}

status=0
report_metric() {
  local name="$1" value="$2" minimum="$3"
  local number verdict="PASS"
  number="$(pct "$value")"
  if ! printf '%s' "$number" | grep -Eq '^[0-9]+([.][0-9]+)?$'; then
    printf '  %-10s %7s%%  (min %s%%)  FAIL (no data)\n' "$name" "${number:-?}" "$minimum"
    status=1
    return
  fi
  if awk "BEGIN { exit !($number < $minimum) }"; then
    verdict="FAIL"
    status=1
  fi
  printf '  %-10s %7s%%  (min %s%%)  %s\n' "$name" "$number" "$minimum" "$verdict"
}

printf '\nCoverage gate (testable code; %s excluded)\n' "$IGNORE"
report_metric lines "$lines_pct" "$MIN_LINES"
report_metric functions "$funcs_pct" "$MIN_FUNCTIONS"
report_metric regions "$regions_pct" "$MIN_REGIONS"

if [ "$run_status" -ne 0 ] || [ "$status" -ne 0 ]; then
  echo "ERROR: coverage gate failed - the failing metric is marked FAIL above;" >&2
  echo "       per-file detail is in $REPORT" >&2
  exit 1
fi
echo "OK - coverage gate passed"
