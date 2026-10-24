#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

# `use-remux-finalize` probes the media URL (not an application API endpoint);
# ADR-044 records that as the single allowed raw-fetch exception.
hits="$(web_grep '\b(fetch|axios)\(' web/src | grep -vE 'use-remux-finalize|types/api|lib/api|lib/client' || true)"
[ -z "$hits" ] || fail "raw HTTP calls outside the generated client boundary:$'\n'$hits"
ok "API access goes through the generated client"
