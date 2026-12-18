#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file migrations/shipped.sha256
require_file migrations/events/shipped.sha256
require_file scripts/check-migrations-append-only.sh
grep -q 'shipped.sha256' migrations/README.md \
  || fail "migrations/README.md must document the shipped migration manifests"
grep -q 'migrations/events/shipped.sha256' migrations/README.md \
  || fail "migrations/README.md must document the events sidecar migration manifest"

bash scripts/check-migrations-append-only.sh >/dev/null \
  || fail "shipped migration guard failed (see scripts/check-migrations-append-only.sh)"

ok "shipped migrations match the append-only manifest"
