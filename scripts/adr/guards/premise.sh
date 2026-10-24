#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q "WIP" .agents/decisions/founding-premise.md || fail "founding premise must state the WIP posture"
ok "founding premise present"
