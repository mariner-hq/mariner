#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rnE 'queryKey: \["' web/src --include='*.ts' --include='*.tsx' | grep -v 'lib/query-keys.ts' | grep -vE '\.test\.|__tests__' || true)"
[ -z "$hits" ] || fail "query-key literals outside query-keys.ts:$'\n'$hits"
ok "query keys are centralized"
