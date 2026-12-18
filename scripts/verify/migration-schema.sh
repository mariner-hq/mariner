#!/usr/bin/env bash
# Migration gate: append-only shipped-migration guard + schema-drift check for
# both the main database and the events sidecar.
#
# First proves every shipped migration still matches its ledger
# (`migrations/shipped.sha256` and `migrations/events/shipped.sha256`, ADR-109)
# and that no unrecorded migration exists. Then applies each migration set to a
# fresh in-memory SQLite database and compares the normalized sqlite_master
# snapshot (`scripts/schema/applied.schema` and
# `scripts/schema/events-applied.schema`). The sqlx-offline gate proves
# migrations apply; this gate proves they are append-only and still produce the
# expected cumulative schemas. The guard failure paths are exercised in
# throwaway sandboxes by scripts/test-migration-guards.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash scripts/check-migrations-append-only.sh
bash scripts/check-migration-schema.sh
bash scripts/test-migration-guards.sh
