#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rInE '^[[:space:]]*(///|//!|//|/\*|\{/\*).*(ADR-[0-9]{3}|MAR-[0-9]{3})' crates/ 2>/dev/null || true)"
[ -z "$hits" ] || fail "ADR-/MAR- references in Rust comments:$'\n'$hits"
hits="$(grep -rInE '^[[:space:]]*(///|//|/\*|\{/\*|\*).*(ADR-[0-9]{3}|MAR-[0-9]{3})' web/src 2>/dev/null | grep -v 'types/api.ts' || true)"
[ -z "$hits" ] || fail "ADR-/MAR- references in web comments:$'\n'$hits"
python3 scripts/adr/check-docs-index.py
python3 scripts/adr/plan-id-scan.py
ok "comment citations + dangling plan ids + docs index"
