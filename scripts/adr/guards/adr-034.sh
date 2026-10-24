#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(web_grep '(@/lib/client|@/lib/mock)' web/src/pages | grep -vE 'use-|\.test\.' || true)"
[ -z "$hits" ] || fail "pages import the API client or mocks directly:$'\n'$hits"
ok "pages consume hooks, not transport values"
