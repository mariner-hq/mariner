#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
grep -q '"react/jsx-key"' web/eslint.config.js \
  || fail "react/jsx-key is not enabled (ADR-053)"
grep -q '"react/no-array-index-key"' web/eslint.config.js \
  || fail "react/no-array-index-key is not enabled (ADR-053)"
ok "stable list-key rules are wired into web lint"
