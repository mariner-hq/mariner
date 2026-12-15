#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q "pre-1.0" .agents/decisions/founding-premise.md || fail "founding premise must state the pre-1.0 posture"
grep -q "No breaking changes" .agents/decisions/founding-premise.md || fail "founding premise must state the no-breaking-changes policy"
if grep -qi "breaking changes are welcome" .agents/decisions/founding-premise.md; then
  fail "founding premise must not welcome breaking changes"
fi
ok "founding premise present"
