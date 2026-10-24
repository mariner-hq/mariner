#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
grep -q '"react/jsx-no-literals"' web/eslint.config.js \
  || fail "react/jsx-no-literals is not enabled (ADR-051)"
ok "user-facing JSX literals are gated by the strings-boundary rule"
