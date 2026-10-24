#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(rust_grep 'pub struct [A-Za-z]+Response\b' crates/api/src | grep -v '/dto/' || true)"
[ -z "$hits" ] || fail "response/request DTOs outside routes/dto:$'\n'$hits"
ok "DTOs live in dedicated dto modules"
