#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
grep -q 'jsxA11y.configs.recommended.rules' web/eslint.config.js \
  || fail "the jsx-a11y recommended rules are not wired into web lint"
grep -q 'eslint-plugin-jsx-a11y' web/package.json \
  || fail "eslint-plugin-jsx-a11y is not a registered web dependency"
ok "accessibility rules are wired into web lint"
