#!/usr/bin/env bash
# Cross-version migration upgrade gate.
#
# Validates the synthetic fixture manifest and opens every checked-in released
# database with the current embedded migrator. Scoped to migration/database
# changes in CI and scripts/verify.sh so it blocks only those PRs.
set -euo pipefail
. "$(dirname "$0")/lib.sh"

python3 scripts/build-upgrade-fixtures.py --check
cargo test -p mariner-db --test upgrade_fixtures -- --ignored --nocapture
