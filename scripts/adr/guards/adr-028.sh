#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file openapi/spec.json
require_file bin/gen-openapi.sh
# Every handler annotated for OpenAPI must live in a module that exposes a
# router() (ADR-028's sub-router convention).
while IFS= read -r f; do
  if grep -q '#\[utoipa::path' "$f" && ! grep -q 'pub fn router()' "$f"; then
    parent="$(dirname "$f")/mod.rs"
    grep -q 'pub fn router()' "$parent" 2>/dev/null || \
      fail "$f has utoipa handlers but neither it nor $parent exposes pub fn router()"
  fi
done < <(find crates/api/src/routes -name '*.rs')
ok "route modules expose router(); OpenAPI spec and generator present"
