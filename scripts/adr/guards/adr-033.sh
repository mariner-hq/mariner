#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(web_grep '(@/lib/client|@/lib/mock|useQuery|useMutation)' web/src/components | grep -vE 'useQueryCache|useQueryClient' | grep -vE '^[^:]+:[0-9]+:[[:space:]]*(//|\*|/\*)' || true)"
[ -z "$hits" ] || fail "presentational components fetch or mutate server data:$'\n'$hits"
ok "components stay presentational"
