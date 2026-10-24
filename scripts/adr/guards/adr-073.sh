#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

bash scripts/check-crate-graph.sh
ok "crate graph matches ADR-073"
