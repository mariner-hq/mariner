#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

# A response struct literal in a route module (outside dto) means a handler
# hand-rolled the mapping instead of calling a constructor.
hits="$(rust_grep '=( )?[A-Z][A-Za-z]*Response \{' crates/api/src/routes | grep -v '/dto/' || true)"
[ -z "$hits" ] || fail "hand-built response DTO literal in a handler:$'\n'$hits"
ok "handlers build DTOs through constructors"
