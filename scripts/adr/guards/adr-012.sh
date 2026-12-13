#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rInE '^[[:space:]]*(///|//!|//|/\*|\{/\*).*(ADR-[0-9]{3}|MAR-[0-9]{3})' crates/ 2>/dev/null || true)"
[ -z "$hits" ] || fail "ADR-/MAR- references in Rust comments:$'\n'$hits"
hits="$(grep -rInE '^[[:space:]]*(///|//|/\*|\{/\*|\*).*(ADR-[0-9]{3}|MAR-[0-9]{3})' web/src 2>/dev/null | grep -v 'types/api.ts' || true)"
[ -z "$hits" ] || fail "ADR-/MAR- references in web comments:$'\n'$hits"
hits="$(grep -rInE 'MAR-[0-9]{3}' docs README.md 2>/dev/null | grep -v '^docs/plans/' || true)"
[ -z "$hits" ] || fail "MAR- references in docs:$'\n'$hits"
hits="$(grep -rInE 'MAR-[0-9]{3}' scripts/ 2>/dev/null || true)"
[ -z "$hits" ] || fail "MAR- references in scripts:$'\n'$hits"
python3 scripts/adr/check-docs-index.py
ok "comment citations + docs/scripts tracker-code ban + docs index"
