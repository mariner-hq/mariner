#!/usr/bin/env bash
# Scoped verification gate for the Mariner monorepo (ADR-032).
#
# This file is a thin orchestrator. Each gate lives in scripts/verify/ and can
# be run on its own:
#
#   bash scripts/verify/rust-test.sh
#   bash scripts/verify/web-lint.sh
#   bash scripts/verify/guards.sh
#
# Flags:
#   --all                 run every gate regardless of the diff
#                         (migration-upgrade stays path-scoped to migrations/DB)
#   --scope=rust|web|all  force a scope, skipping detection
#   --base=<ref>          diff against <ref> instead of HEAD
#   --only=a,b            run only the named gates
#   --skip=a,b            skip the named gates
#   --serial              run gates one at a time (default is parallel where safe)
#   --list                print the gates that would run, then exit
#
# Gate names: rust-check, rust-fmt, rust-clippy, rust-test, rust-nextest,
#             sqlx-offline, migration-schema, migration-upgrade, guards, crate-graph,
#             web-typecheck, web-lint, web-audit, web-test, web-build, openapi-drift,
#             openapi-breaking, otel-feature-matrix
set -euo pipefail

. "$(dirname "$0")/verify/lib.sh"

ALL=0
SCOPE=""
BASE="HEAD"
ONLY=""
SKIP=""
SERIAL=0
LIST=0

while [ $# -gt 0 ]; do
  case "$1" in
    --all) ALL=1 ;;
    --scope=rust|--scope=web|--scope=all) SCOPE="${1#--scope=}" ;;
    --scope=*) echo "ERROR: --scope must be one of rust|web|all" >&2; exit 2 ;;
    --base=*) BASE="${1#--base=}" ;;
    --only=*) ONLY="${1#--only=}" ;;
    --skip=*) SKIP="${1#--skip=}" ;;
    --serial) SERIAL=1 ;;
    --list) LIST=1 ;;
    --jobs=*) ;; # accepted for compatibility; parallelism is automatic
    *) echo "ERROR: unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

if ! git rev-parse --verify "$BASE^{commit}" >/dev/null 2>&1; then
  echo "ERROR: --base ref '$BASE' is not a commit" >&2
  exit 2
fi
# Gate scripts run without arguments; expose the scoped base to openapi-breaking.
export OPENAPI_BASE_REF="$BASE"

ALL_GATES=(guards rust-check rust-fmt rust-clippy rust-test rust-nextest sqlx-offline migration-schema migration-upgrade crate-graph \
           deny audit openapi-drift openapi-breaking rust-coverage otel-feature-matrix \
           web-typecheck web-lint web-audit web-test web-build web-coverage)

# The plain Rust test gate: nextest when it is installed (fast, one process per
# test, every failure in one pass), cargo test otherwise. `--all` and CI run the
# coverage gate instead, which picks the same runner internally -- the suite is
# never executed twice (ADR-032).
test_gate() {
  if command -v cargo-nextest >/dev/null 2>&1; then
    echo rust-nextest
  else
    echo rust-test
  fi
}

valid_gate() {
  local candidate="$1" gate
  for gate in "${ALL_GATES[@]}"; do
    [ "$candidate" = "$gate" ] && return 0
  done
  return 1
}

if [ -n "$ONLY" ]; then
  IFS=',' read -r -a requested <<< "$ONLY"
  for gate in "${requested[@]}"; do
    valid_gate "$gate" || {
      echo "ERROR: unknown gate '$gate'; valid gates: ${ALL_GATES[*]}" >&2
      exit 2
    }
  done
fi
if [ -n "$SKIP" ]; then
  IFS=',' read -r -a skipped <<< "$SKIP"
  for gate in "${skipped[@]}"; do
    valid_gate "$gate" || {
      echo "ERROR: unknown gate '$gate'; valid gates: ${ALL_GATES[*]}" >&2
      exit 2
    }
  done
fi

detect_scopes "$BASE"

if [ "$SCOPE" = "rust" ]; then HAS_RUST=1; HAS_WEB=0; HAS_WEB_LITE=0; HAS_BRIDGE=0; fi
if [ "$SCOPE" = "web" ]; then HAS_RUST=0; HAS_WEB=1; HAS_WEB_LITE=0; HAS_BRIDGE=0; HAS_MIGRATIONS=0; fi
FULL=0
if [ "$SCOPE" = "all" ] || [ "$ALL" = "1" ]; then
  HAS_RUST=1; HAS_WEB=1; HAS_WEB_LITE=0; HAS_BRIDGE=1; FULL=1
fi

gates=()
add_gate() { gates+=("$1"); }

if [ -n "$ONLY" ]; then
  IFS=',' read -r -a requested <<< "$ONLY"
  gates=("${requested[@]}")
else
  # Guards always run: they enforce ADR format and code invariants even on
  # docs-only changes.
  add_gate guards
  if [ "$HAS_RUST" = "1" ]; then
    add_gate rust-check
    add_gate rust-fmt
    add_gate rust-clippy
    add_gate sqlx-offline
    add_gate migration-schema
    [ "$HAS_MIGRATIONS" = "1" ] && add_gate migration-upgrade
    add_gate deny
    add_gate audit
    [ "$FULL" = "0" ] && add_gate "$(test_gate)"
    add_gate crate-graph
  fi
  if [ "$FULL" = "1" ]; then add_gate rust-coverage; fi
  if [ "$FULL" = "1" ] && [ "$HAS_RUST" = "1" ]; then add_gate otel-feature-matrix; fi
  if [ "$HAS_MIGRATIONS" = "1" ] && [ "$HAS_RUST" = "0" ]; then add_gate migration-upgrade; fi
  if [ "$HAS_BRIDGE" = "1" ]; then
    add_gate openapi-drift
    add_gate openapi-breaking
  fi
  if [ "$HAS_WEB" = "1" ] || [ "$HAS_WEB_LITE" = "1" ]; then
    add_gate web-typecheck
    add_gate web-lint
    add_gate web-audit
  fi
  if [ "$HAS_WEB" = "1" ]; then
    [ "$FULL" = "0" ] && add_gate web-test
    add_gate web-build
  fi
  if [ "$FULL" = "1" ]; then add_gate web-coverage; fi
fi

if [ -n "$SKIP" ]; then
  IFS=',' read -r -a skipped <<< "$SKIP"
  kept=()
  for gate in "${gates[@]}"; do
    drop=0
    for s in "${skipped[@]}"; do [ "$gate" = "$s" ] && drop=1; done
    [ "$drop" = "0" ] && kept+=("$gate")
  done
  gates=("${kept[@]}")
  if [ "$FULL" = "1" ]; then
    printf '%s\n' "${gates[@]}" | grep -qx 'rust-coverage' || {
      [ "$HAS_RUST" = "1" ] && gates+=("$(test_gate)")
    }
    if [ "$HAS_WEB" = "1" ]; then
      printf '%s\n' "${gates[@]}" | grep -qx 'web-coverage' || gates+=(web-test)
    fi
  fi
fi

echo ""
echo "=== Mariner verification (scoped, ADR-032) ==="
echo ""
if [ -n "$CHANGED" ]; then
  echo "Changed paths (vs $BASE):"
  while IFS= read -r f; do [ -n "$f" ] && echo "  $f"; done <<< "$CHANGED"
  echo ""
fi
if [ "${#gates[@]}" -eq 0 ]; then
  echo "No gates selected — use --all or --only=<gate>."
  exit 0
fi
echo "Gates: ${gates[*]}"
echo ""

if [ "$LIST" = "1" ]; then
  exit 0
fi

# Web gates need node_modules before they can run in parallel.
if printf '%s\n' "${gates[@]}" | grep -q '^web-'; then
  ensure_web_modules
fi

run_gate() {
  local name="$1"
  local log="$LOGS/$name.log"
  if bash "scripts/verify/$name.sh" >"$log" 2>&1; then
    echo "PASS  $name"
    return 0
  fi
  echo "FAIL  $name (log: $log)" >&2
  cat "$log" >&2
  return 1
}

# Cargo gates share one target-directory lock, so they run in a fixed order;
# openapi-breaking joins that chain because openapi-drift regenerates the spec
# it reads. Everything that does not need that ordering runs in parallel.
CARGO_GATES="rust-check rust-fmt rust-clippy rust-test rust-nextest sqlx-offline openapi-drift openapi-breaking rust-coverage"
is_cargo_gate() {
  case " $CARGO_GATES " in *" $1 "*) return 0 ;; *) return 1 ;; esac
}

failed=0
if [ "$SERIAL" = "1" ]; then
  for gate in "${gates[@]}"; do
    run_gate "$gate" || failed=1
  done
else
  pids=()
  names=()
  for gate in "${gates[@]}"; do
    is_cargo_gate "$gate" && continue
    ( bash "scripts/verify/$gate.sh" >"$LOGS/$gate.log" 2>&1 ) &
    pids+=("$!")
    names+=("$gate")
  done
  for gate in "${gates[@]}"; do
    is_cargo_gate "$gate" || continue
    run_gate "$gate" || failed=1
  done
  for i in "${!pids[@]}"; do
    if wait "${pids[$i]}"; then
      echo "PASS  ${names[$i]}"
    else
      echo "FAIL  ${names[$i]} (log: $LOGS/${names[$i]}.log)" >&2
      cat "$LOGS/${names[$i]}.log" >&2
      failed=1
    fi
  done
fi

echo ""
if [ "$failed" -ne 0 ]; then
  echo "Verification FAILED" >&2
  exit 1
fi
echo "All checks passed."
echo ""
