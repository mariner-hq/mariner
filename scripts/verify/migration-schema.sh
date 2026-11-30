#!/usr/bin/env bash
# Migration-baseline drift gate (ADR-003 / MAR-131).
#
# Applies migrations/*.sql to a fresh in-memory SQLite database and compares
# the normalized sqlite_master snapshot with scripts/schema/0.1.0.schema.
# The sqlx-offline gate proves migrations apply; this gate proves they still
# produce the frozen 0.1.0 schema.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash scripts/check-migration-schema.sh
