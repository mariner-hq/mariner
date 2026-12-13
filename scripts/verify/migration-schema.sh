#!/usr/bin/env bash
# Migration-schema drift gate (ADR-003 / MAR-131).
#
# Applies migrations/*.sql to a fresh in-memory SQLite database and compares
# the normalized sqlite_master snapshot with scripts/schema/applied.schema.
# The sqlx-offline gate proves migrations apply; this gate proves they still
# produce the expected cumulative schema.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash scripts/check-migration-schema.sh
