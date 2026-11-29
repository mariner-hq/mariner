#!/usr/bin/env bash
# Telemetry feature matrix (ADR-032 gate).
#
# Proves three things in one place:
#   1. the default workspace build is green;
#   2. the default dependency graph contains no OpenTelemetry crate — the
#      `telemetry` feature is genuinely opt-in, not just runtime-gated;
#   3. the `telemetry` feature compiles and its own tests pass.
#
# The tree assertion is a hard gate: if an OTel crate ever becomes a
# non-optional dependency, `cargo tree -e features` lists it and this fails.
set -euo pipefail
. "$(dirname "$0")/lib.sh"

echo "── default workspace check ──"
cargo check --workspace

echo "── default dependency graph must be OTel-free ──"
default_tree="$(cargo tree --workspace -e features --prefix none)"
otel_deps="$(printf '%s\n' "$default_tree" | grep -Ei '^(opentelemetry|tracing-opentelemetry)' || true)"
if [ -n "$otel_deps" ]; then
  {
    echo "ERROR: the default build pulls OpenTelemetry dependencies:"
    printf '%s\n' "$otel_deps"
    echo
    echo "They must stay behind optional, feature-gated dependencies."
  } >&2
  exit 1
fi
echo "OK - default dependency graph has no OTel crates"

echo "── telemetry feature check ──"
cargo check -p mariner --features telemetry

echo "── telemetry feature tests ──"
cargo test -p mariner-core --features telemetry telemetry
cargo test -p api --features telemetry middleware::telemetry
