#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

# 1. No persona-specific shell code. Personas are theme packages (ADR-089).
[ ! -d web/src/features/personas ] || fail \
  "features/personas is banned; personas are theme packages (ADR-089)"
hits="$(grep -rn "data-persona" web/src 2>/dev/null || true)"
[ -z "$hits" ] || fail \
  "data-persona is banned; use data-theme / data-* layout roles (ADR-089):"$'\n'"$hits"

# 2. Every @theme token must be a runtime variable, never a build-time literal.
theme_block="$(awk '/@theme inline \{/{f=1;next} f&&/^\}/{f=0} f' web/src/index.css)"
lit="$(printf '%s\n' "$theme_block" | awk '
  /^[[:space:]]*--(color|radius|spacing|text|font)(-|:)/ {
    line = $0
    value = $0
    sub(/^[[:space:]]*--[^:]+:[[:space:]]*/, "", value)
    if (value !~ /^(var|calc)\(/) print line
  }')"
[ -z "$lit" ] || fail \
  "theme tokens must reference var(--theme-*), not literals (ADR-089):"$'\n'"$lit"

# 3. Shell geometry is centralised in CSS variables, not component offsets.
hits="$(grep -rnE 'lg:pl-(28|72)|pt-44|lg:pt-48|lg:left-(20|64)' \
  web/src/components/shell --include='*.tsx' 2>/dev/null || true)"
[ -z "$hits" ] || fail \
  "shell offsets must come from --shell-* variables (ADR-089):"$'\n'"$hits"

ok "themes are declarative packages; tokens are runtime variables"
