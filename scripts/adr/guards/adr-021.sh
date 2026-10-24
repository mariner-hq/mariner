#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

bash scripts/check-crate-graph.sh >/dev/null || fail "crate graph violates the allowed edges"
ok "dependencies point inward (crate graph)"
