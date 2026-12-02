#!/usr/bin/env bash
# Production dependency advisories gate (ADR-032).
#
# Gates the shipped dependency tree only: a dev/build-time advisory is a
# supply-chain concern, but it cannot reach a user, and gating on it would
# block every PR until the test toolchain moves (the Vitest major). The Rust
# side has the equivalent gate in `scripts/verify/audit.sh`.
set -euo pipefail
. "$(dirname "$0")/lib.sh"
ensure_web_modules
( cd web && pnpm audit --prod )
