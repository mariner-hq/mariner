#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

head -n 3 web/src/types/api.ts | grep -qiE 'generated|openapi' || fail "web/src/types/api.ts must remain generated"
require_file web/scripts/codegen.mjs
grep -q 'codegen' web/package.json || fail "the codegen script is missing"
ok "generated API types are the source of truth"
