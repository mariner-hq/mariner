#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(rust_grep 'std::fs::' crates/api/src)"
[ -z "$hits" ] || fail "blocking std::fs in the API layer:$'\n'$hits"
hits="$(rust_grep 'std::process::Command' crates/api/src)"
[ -z "$hits" ] || fail "blocking std::process::Command in the API layer:$'\n'$hits"
hits="$(rust_grep 'std::thread::sleep' crates/api/src crates/core/src)"
[ -z "$hits" ] || fail "std::thread::sleep in async code:$'\n'$hits"
ok "no blocking std I/O, process, or thread sleeps in handlers/services"
