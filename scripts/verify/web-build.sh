#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
ensure_web_modules
# Typecheck is its own gate (web-typecheck); build only the bundle here so a
# full verification does not run tsc twice.
( cd web && pnpm exec vite build )
