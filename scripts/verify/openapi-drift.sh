#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
# The checked-in spec and the generated client must both match the binary.
bash bin/gen-openapi.sh
( cd web && pnpm run codegen )
if ! git diff --exit-code -- openapi/spec.json web/src/types/api.ts web/src/lib/client.ts; then
  echo "ERROR: generated API artifacts are stale; commit the regenerated files" >&2
  exit 1
fi
