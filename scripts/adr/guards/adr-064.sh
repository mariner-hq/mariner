#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rnE '"(redux|@reduxjs/toolkit|zustand|jotai|mobx|mobx-react|recoil|valtio|swr)"' web/package.json || true)"
[ -z "$hits" ] || fail "non-TanStack state/query libraries are banned:$'\n'$hits"
grep -q '"@tanstack/react-query"' web/package.json || fail "TanStack Query must own server state"
ok "React state stays boring (TanStack Query only)"
