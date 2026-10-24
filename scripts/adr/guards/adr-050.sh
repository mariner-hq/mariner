#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rnE 'style=\{\{' web/src --include='*.tsx' | grep -vE '\.test\.|__tests__' || true)"
[ -z "$hits" ] || fail "inline layout styles are banned; use Tailwind utilities:$'\n'$hits"
hits="$(find web/src -name '*.module.css' -o -name '*.module.scss' | grep -v node_modules || true)"
[ -z "$hits" ] || fail "CSS modules are banned:$'\n'$hits"
ok "styling uses the design system + Tailwind"
