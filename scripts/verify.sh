#!/bin/bash
# Scoped verification gate for the Mariner monorepo (ADR-032).
#
# Auto-detects which packages the change touches and runs only the relevant
# checks, so a web-only change doesn't pay for the cargo gates and a
# backend-only change doesn't pay for the pnpm gates.
#
# Scope classes (path -> first match wins):
#   rust    crates/, Cargo.toml, Cargo.lock, rust-toolchain.toml,
#           migrations/, mariner.toml.example, bin/
#   web     web/ (web/dist and web/node_modules are gitignored)
#   bridge  crates/api/, openapi/, bin/gen-openapi.sh  -> implies the web
#           typecheck+lint tier: an API-surface change must prove the
#           regenerated client still compiles (ADR-028/031)
#   docs    everything else (docs/, .agents/, README.md, Dockerfile,
#           LICENSE-*) -> no code gates
#
# Flags:
#   --all            run every gate regardless of the diff
#   --scope=rust|web|all   force a scope, skipping detection
#   --base=<ref>     diff against <ref> instead of HEAD (CI use)
set -euo pipefail

ALL=0
SCOPE=""
BASE="HEAD"

while [ $# -gt 0 ]; do
  case "$1" in
    --all) ALL=1 ;;
    --scope=rust|--scope=web|--scope=all) SCOPE="${1#--scope=}" ;;
    --scope=*) echo "ERROR: --scope must be one of rust|web|all" >&2; exit 2 ;;
    --base=*) BASE="${1#--base=}" ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

if ! git rev-parse --verify "$BASE^{commit}" >/dev/null 2>&1; then
  echo "ERROR: --base ref '$BASE' is not a commit" >&2
  exit 2
fi

# --- change detection -------------------------------------------------------
# Staged + unstaged vs BASE, plus untracked files (e.g. a brand-new web/).
changed=$( { git diff --name-only "$BASE" || true; git diff --cached --name-only "$BASE" || true; git ls-files --others --exclude-standard || true; } | sort -u )

# --- path -> scope mapping --------------------------------------------------
to_scope() {
  case "$1" in
    crates/api/*|openapi/*|bin/gen-openapi.sh) echo "bridge" ;;
    crates/*|Cargo.toml|Cargo.lock|rust-toolchain.toml|migrations/*|mariner.toml.example|bin/*) echo "rust" ;;
    web/*) echo "web" ;;
    *) echo "docs" ;;
  esac
}

has_rust=0
has_web=0
has_web_lite=0
has_bridge=0
for f in $changed; do
  case "$(to_scope "$f")" in
    rust) has_rust=1 ;;
    web) has_web=1 ;;
    bridge) has_bridge=1; has_rust=1 ;;  # bridge implies rust — the API crate is Rust code
  esac
done

# --- explicit overrides -----------------------------------------------------
if [ "$SCOPE" = "rust" ]; then has_rust=1; has_web=0; has_web_lite=0; has_bridge=0; fi
if [ "$SCOPE" = "web" ]; then has_rust=0; has_web=1; has_web_lite=0; has_bridge=0; fi
if [ "$SCOPE" = "all" ] || [ "$ALL" = "1" ]; then has_rust=1; has_web=1; has_web_lite=0; has_bridge=0; fi

# --- bridge ripple: an API-surface change implies web typecheck+lint only ---
# (the full web tier runs when web/ files actually changed; ADR-032)
if [ "$has_bridge" = "1" ] && [ "$has_web" = "0" ]; then has_web_lite=1; fi

echo ""
echo "=== Mariner verification (scoped, ADR-032) ==="
echo ""

if [ -z "$changed" ]; then
  echo "No changes detected against $BASE — use --all to run the full gate."
  exit 0
fi

echo "Changed paths (vs $BASE):"
while IFS= read -r f; do
  [ -n "$f" ] && echo "  $f"
done <<< "$changed"
echo ""
[ "$has_rust" = "1" ] && echo "Rust scope: ON"
if [ "$has_web" = "1" ]; then
  echo "Web scope: ON"
elif [ "$has_web_lite" = "1" ]; then
  echo "Web scope: ON (typecheck+lint only — bridge ripple)"
fi
echo ""

if [ "$has_rust" = "0" ] && [ "$has_web" = "0" ] && [ "$has_web_lite" = "0" ]; then
  echo "Docs/infra-only change — no code gates. Use --all to run the full gate."
  exit 0
fi

total=0
[ "$has_rust" = "1" ] && total=$((total + 9))
[ "$has_web" = "1" ] && total=$((total + 3))
[ "$has_web_lite" = "1" ] && total=$((total + 2))
n=0

# --- cargo gates (rust scope) ----------------------------------------------
if [ "$has_rust" = "1" ]; then
  if [ ! -f "Cargo.toml" ]; then
    echo "SKIP - cargo gates: workspace not yet initialised (pre-MAR-001)"
  else
    n=$((n + 1)); echo "[$n/$total] cargo check (workspace)..."
    cargo check --workspace
    echo "OK - workspace compiles"

    # Production-mode gate: `cargo check --workspace` unifies the test-utils
    # feature (mariner-bench enables it as a normal dependency), which masks
    # handler-to-repository layering breaches that only show when the api
    # crate is checked against core WITHOUT test-utils. This step catches them.
    n=$((n + 1)); echo "[$n/$total] cargo check -p api (production mode)..."
    cargo check -p api
    echo "OK - api compiles against core without test-utils"

    n=$((n + 1)); echo "[$n/$total] cargo fmt check..."
    cargo fmt --all -- --check
    echo "OK - formatting clean"

    n=$((n + 1)); echo "[$n/$total] crate graph check (ADR-073)..."
    bash scripts/check-crate-graph.sh
    echo "OK - crate graph enforced"

    n=$((n + 1)); echo "[$n/$total] Rust comment-citation guard (ADR-012)..."
    comment_hits=$(grep -rInE '^[[:space:]]*(///|//!|//|/\*|\{/\*).*(ADR-[0-9]{3}|MAR-[0-9]{3})' crates/ 2>/dev/null || true)
    if [ -n "$comment_hits" ]; then
      echo "ERROR: ADR-/MAR- references in code comments (ADR-012):" >&2
      echo "$comment_hits" >&2
      exit 1
    fi
    echo "OK - no ADR-/MAR- references in Rust comments"

    n=$((n + 1)); echo "[$n/$total] cargo clippy..."
    cargo clippy --workspace --all-targets -- -D warnings
    echo "OK - clippy clean"

    n=$((n + 1)); echo "[$n/$total] write-SQL invariant grep..."
    write_sql=$(grep -rnE "\b(INSERT INTO|UPDATE |DELETE FROM|ON CONFLICT)\b" crates/ 2>/dev/null \
      | grep -vE "crates/db/src/write_actor/|crates/db/src/write_actor\.rs|activity_feed" \
      | grep -vE "://|//" || true)
    if [ -n "$write_sql" ]; then
      echo "ERROR: SQLite write SQL found outside write_actor.rs / activity_feed:" >&2
      echo "$write_sql" >&2
      exit 1
    fi
    echo "OK - write SQL lives only in write_actor.rs + activity_feed"

    n=$((n + 1)); echo "[$n/$total] crate-alias guard (ADR-073 rule 5)..."
    alias_hits=$(grep -rnE "pub use mariner_[a-z_]+ as " crates/ 2>/dev/null || true)
    if [ -n "$alias_hits" ]; then
      echo "ERROR: module/crate aliases are banned (ADR-073 rule 5); use an explicit type-level 'pub use':" >&2
      echo "$alias_hits" >&2
      exit 1
    fi
    echo "OK - no module/crate aliases"

    n=$((n + 1)); echo "[$n/$total] cargo test..."
    cargo test --workspace
    echo "OK - tests pass"
  fi
else
  echo "SKIP - cargo gates (no Rust changes)"
fi

# --- forgotten-codegen guard (bridge scope) --------------------------------
if [ "$has_bridge" = "1" ]; then
  if ! printf '%s\n' "$changed" | grep -qE '^(openapi/spec\.json|web/src/types/api\.ts)$'; then
    echo ""
    echo "WARNING: API surface changed (crates/api/, openapi/, or bin/gen-openapi.sh)"
    echo "but neither openapi/spec.json nor web/src/types/api.ts were updated."
    echo "Run: bash bin/gen-openapi.sh && cd web && pnpm run codegen"
    echo "and commit both regenerated files (ADR-028 / ADR-031)."
    echo ""
  fi
fi

# --- pnpm gates (web scope) -------------------------------------------------
if [ "$has_web" = "1" ] || [ "$has_web_lite" = "1" ]; then
  if [ ! -d "web" ] || [ ! -f "web/package.json" ]; then
    echo "SKIP - web gates: web/ not present (MAR-074 not scaffolded)"
  else
    n=$((n + 1)); echo "[$n/$total] web typecheck + lint..."
    ( cd web && pnpm run typecheck && pnpm run lint )
    echo "OK - web typecheck + lint clean"

    n=$((n + 1)); echo "[$n/$total] web comment-citation guard (ADR-012)..."
    web_comment_hits=$(grep -rInE '^[[:space:]]*(///|//|/\*|\{/\*|\*).*(ADR-[0-9]{3}|MAR-[0-9]{3})' web/src 2>/dev/null | grep -v 'types/api.ts' || true)
    if [ -n "$web_comment_hits" ]; then
      echo "ERROR: ADR-/MAR- references in web comments (ADR-012):" >&2
      echo "$web_comment_hits" >&2
      exit 1
    fi
    echo "OK - no ADR-/MAR- references in web comments"

    if [ "$has_web" = "1" ]; then
      n=$((n + 1)); echo "[$n/$total] web test + build..."
      ( cd web && pnpm run test && pnpm run build )
      echo "OK - web tests pass + production build succeeds"
    else
      echo "SKIP - web test + build (bridge-only change; no web/ files touched)"
    fi
  fi
else
  echo "SKIP - web gates (no web changes)"
fi

echo ""
echo "All checks passed."
echo ""
