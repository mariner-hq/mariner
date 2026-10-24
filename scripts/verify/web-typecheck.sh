#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
ensure_web_modules
( cd web && pnpm run typecheck )
