#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

grep -q 'test_example_toml_structure' crates/core/src/config/tests.rs || fail "the example-TOML structure test is missing"
grep -q 'MARINER_ENV_VARS' crates/core/src/config/tests.rs || fail "the env-var cleanup list is missing"
require_file mariner.toml.example
ok "config integrity test + env-var registry present"
