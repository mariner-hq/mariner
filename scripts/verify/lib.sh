#!/usr/bin/env bash
# Shared helpers for scripts/verify/*. Source, don't execute.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

# Static sqlx macros (ADR-003) compile against the checked-in `.sqlx` cache,
# never a live database; regenerate with `cargo sqlx prepare --workspace`.
# `.cargo/config.toml` sets the same default for bare cargo commands.
export SQLX_OFFLINE="${SQLX_OFFLINE:-true}"

LOGS="$ROOT/target/verify-logs"
mkdir -p "$LOGS"

changed_paths() {
  local base="${1:-HEAD}"
  {
    git diff --name-only "$base" || true
    git diff --cached --name-only "$base" || true
    git ls-files --others --exclude-standard || true
  } | sort -u
}

to_scope() {
  case "$1" in
    crates/api/src/routes/*|crates/api/src/lib.rs|crates/api/src/error.rs|openapi/*|bin/gen-openapi.sh) echo "bridge" ;;
    crates/*|Cargo.toml|Cargo.lock|rust-toolchain.toml|clippy.toml|migrations/*|mariner.toml.example|bin/*|.sqlx/*|.cargo/config.toml) echo "rust" ;;
    web/*|CHANGELOG.md) echo "web" ;;
    *) echo "docs" ;;
  esac
}

detect_scopes() {
  local base="$1"
  HAS_RUST=0 HAS_WEB=0 HAS_WEB_LITE=0 HAS_BRIDGE=0 HAS_MIGRATIONS=0
  local changed
  changed="$(changed_paths "$base")"
  CHANGED="$changed"
  for f in $changed; do
    case "$f" in
      migrations/*|crates/db/*|scripts/verify/migration-upgrade.sh|scripts/build-upgrade-fixtures.py)
        HAS_MIGRATIONS=1 ;;
    esac
    case "$(to_scope "$f")" in
      rust) HAS_RUST=1 ;;
      web) HAS_WEB=1 ;;
      bridge) HAS_BRIDGE=1; HAS_RUST=1 ;;
    esac
  done
  if [ "$HAS_BRIDGE" = "1" ] && [ "$HAS_WEB" = "0" ]; then
    HAS_WEB_LITE=1
  fi
}

# Ensure the web toolchain is present before any web gate runs.
ensure_web_modules() {
  if [ ! -d web/node_modules ]; then
    echo "Installing web dependencies..."
    ( cd web && pnpm install --frozen-lockfile )
  fi
}
