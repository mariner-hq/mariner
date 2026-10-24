#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(grep -rniE '(stripe|paypal|paddle|revenuecat|subscription|paywall)' Cargo.toml crates/*/Cargo.toml web/package.json 2>/dev/null || true)"
[ -z "$hits" ] || fail "payment/paywall dependencies are banned:$'\n'$hits"
hits="$(grep -rnE '(stripe|paypal|paddle|revenuecat)' crates/*/src web/src --include='*.rs' --include='*.ts' --include='*.tsx' 2>/dev/null || true)"
[ -z "$hits" ] || fail "payment/paywall code is banned:$'\n'$hits"
ok "no payment or paywall surface"
