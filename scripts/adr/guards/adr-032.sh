#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file scripts/verify.sh
require_file scripts/verify/lib.sh
[ "$(source scripts/verify/lib.sh && to_scope CHANGELOG.md)" = web ] ||
  fail "CHANGELOG.md is bundled into the web UI and must trigger web verification"
for gate in rust-check rust-fmt rust-clippy rust-test rust-nextest guards crate-graph \
            web-typecheck web-lint web-test web-build openapi-drift openapi-breaking \
            rust-coverage web-coverage; do
  require_file "scripts/verify/$gate.sh"
  [ -x "scripts/verify/$gate.sh" ] || fail "scripts/verify/$gate.sh is not executable"
done
# Scheduled, non-gating depth checks promised by the rule (Miri, criterion) and
# their documentation anchor.
require_file .github/workflows/miri.yml
require_file .github/workflows/benchmarks.yml
require_file crates/mariner-bench/benches/filename_parse.rs
require_file docs/testing.md
grep -q -- '--scope=' scripts/verify.sh || fail "verify.sh must support --scope"
grep -q -- '--all' scripts/verify.sh || fail "verify.sh must support --all"
grep -q -- '--only=' scripts/verify.sh || fail "verify.sh must support --only"
grep -q -- '--serial' scripts/verify.sh || fail "verify.sh must support --serial"

while IFS= read -r f; do
  bash -n "$f" || fail "shell syntax error in $f"
done < <(find scripts/verify scripts/adr -name '*.sh')
while IFS= read -r f; do
  python3 -c 'import sys; compile(open(sys.argv[1]).read(), sys.argv[1], "exec")' "$f" \
    || fail "python syntax error in $f"
done < <(find scripts/adr -name '*.py')
bash -n scripts/verify.sh || fail "shell syntax error in scripts/verify.sh"
ok "change-scoped verification entry point, gates, and scripts are syntactically valid"
