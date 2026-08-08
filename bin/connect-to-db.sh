#!/usr/bin/env bash
# Open a SQLite session against a Mariner database file.
# Usage: bash bin/db.sh <path-to-mariner.db>

set -euo pipefail

DB="${1:-./data/mariner.db}"

if ! command -v sqlite3 &>/dev/null; then
  echo "sqlite3 is not installed. Install it with your package manager." >&2
  exit 1
fi

if [[ ! -f "$DB" ]]; then
  echo "Database file not found: $DB" >&2
  exit 1
fi

echo "Connected to $DB"
echo "Type .tables to list tables, .schema <table> for schema, .quit to exit."
echo "---"

sqlite3 "$DB"
