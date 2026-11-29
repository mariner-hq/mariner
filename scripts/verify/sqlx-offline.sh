#!/usr/bin/env bash
# Fail when the checked-in `.sqlx` offline query metadata is stale (ADR-003).
#
# Static `sqlx::query!` / `query_as!` macros are validated at compile time
# against `.sqlx`, so metadata must be regenerated whenever a macro's SQL text
# or the schema it targets changes. This gate rebuilds the metadata from a
# throwaway database created by the migrations and compares it byte-for-byte
# with what is committed:
#
#   cargo sqlx prepare --check --workspace --database-url sqlite://…
#
# Regenerate with:
#   cargo sqlx database setup --database-url "$DATABASE_URL"
#   DATABASE_URL=… cargo sqlx prepare --workspace
set -euo pipefail
. "$(dirname "$0")/lib.sh"

SQLX_CLI_VERSION="0.9"

if ! cargo sqlx --version >/dev/null 2>&1; then
  echo "ERROR: sqlx-cli ${SQLX_CLI_VERSION}.x is required for this gate." >&2
  echo "       cargo install sqlx-cli --version ${SQLX_CLI_VERSION}.1 --locked \\" >&2
  echo "         --no-default-features --features sqlite,rustls" >&2
  exit 1
fi

installed="$(cargo sqlx --version | awk '{print $2}')"
case "$installed" in
  "${SQLX_CLI_VERSION}".*) ;;
  *)
    echo "ERROR: sqlx-cli ${installed} does not match the workspace sqlx ${SQLX_CLI_VERSION}.x;" >&2
    echo "       the offline metadata format is version-coupled. Install sqlx-cli ${SQLX_CLI_VERSION}.x." >&2
    exit 1
    ;;
esac

[ -d .sqlx ] || {
  echo "ERROR: .sqlx/ is missing; run 'cargo sqlx prepare --workspace' and commit the result." >&2
  exit 1
}

queries="$(find .sqlx -maxdepth 1 -name 'query-*.json' | wc -l | tr -d ' ')"
[ "$queries" -gt 0 ] || {
  echo "ERROR: .sqlx/ contains no query metadata; at least one static query must be macro-checked." >&2
  exit 1
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
db_url="sqlite://${tmp}/sqlx-prepare-check.db"

# A live database built only from migrations is the reference schema; it is
# discarded, so the gate never depends on a developer's local database.
cargo sqlx database setup --database-url "$db_url" >/dev/null

# --all-targets so a macro added in a test is caught too.
cargo sqlx prepare --check --workspace --database-url "$db_url" -- --all-targets

echo "OK - .sqlx metadata is current (${queries} queries)"
