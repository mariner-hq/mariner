#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

# 1. The regression test exists and still exercises all three default phases.
test_file="crates/core/src/library_write_safety_tests.rs"
require_file "$test_file"
grep -q "async fn default_pipeline_writes_nothing_inside_a_read_only_library_root" \
  "$test_file" || fail "missing the ADR-105 regression test in $test_file"
grep -q "ScannerService" "$test_file" || fail "ADR-105 test no longer runs the scanner"
grep -q "ProbeService" "$test_file" || fail "ADR-105 test no longer runs the probe phase"
grep -q "EnrichmentService" "$test_file" || fail "ADR-105 test no longer runs enrichment"

# 2. Production read paths contain no filesystem mutators. Library state lives
#    in the database; cache writers live outside these modules.
hits="$(rust_grep \
  '(fs|tokio::fs)::(write|create|create_dir|rename|copy|remove|set_permissions)' \
  crates/core/src/scanner crates/core/src/services/catalog/enrichment)"
[ -z "$hits" ] || fail \
  "library read paths must not mutate the filesystem (ADR-105):"$'\n'"$hits"

# 3. NFO export stays unwired until opt-in + canonicalize/containment land.
hits="$(rust_grep \
  'providers::export|nfo::export|use mariner_providers::\{[^}]*\bexport' \
  crates/core crates/api crates/db crates/mariner crates/media)"
[ -z "$hits" ] || fail \
  "mariner_providers::export has a production caller without ADR-105 opt-in + containment:"$'\n'"$hits"

# 4. The architecture doc links the rule and the proving test.
grep -q "ADR-105" docs/architecture.md || fail \
  "docs/architecture.md must link ADR-105 (library roots are read-only by default)"
grep -q "library_write_safety_tests" docs/architecture.md || fail \
  "docs/architecture.md must name the ADR-105 regression test"

ok "library roots are read-only by default (ADR-105)"
