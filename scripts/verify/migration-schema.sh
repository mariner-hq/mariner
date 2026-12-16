#!/usr/bin/env bash
# Migration gate: append-only shipped-migration guard + schema-drift check.
#
# First proves every shipped migration still matches migrations/shipped.sha256
# and that no unrecorded migration exists (ADR-109). Then applies
# migrations/*.sql to a fresh in-memory SQLite database and compares the
# normalized sqlite_master snapshot with scripts/schema/applied.schema. The
# sqlx-offline gate proves migrations apply; this gate proves they are
# append-only and still produce the expected cumulative schema.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash scripts/check-migrations-append-only.sh
bash scripts/check-migration-schema.sh
