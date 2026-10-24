#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
cargo check --workspace
# Production-mode gate: `--workspace` unifies the test-utils feature
# (mariner-bench enables it), masking handler-to-repository layering breaches.
cargo check -p api
