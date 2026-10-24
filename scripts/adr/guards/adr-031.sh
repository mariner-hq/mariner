#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file web/package.json
require_file web/vite.config.ts
grep -q '"react"' web/package.json || fail "React missing from web/package.json"
grep -q '"vite"' web/package.json || fail "Vite missing"
grep -q 'openapi-typescript' web/package.json || fail "openapi-typescript missing"
grep -q '"type": "module"' web/package.json || fail "web must be an ES module package"
grep -q 'session' crates/api/src/routes/identity/auth.rs || fail "session cookie auth missing"
ok "React SPA + generated types + cookie auth"
