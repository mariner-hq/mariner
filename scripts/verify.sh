#!/bin/bash
set -e

echo ""
echo "=== Mariner verification ==="
echo ""

echo "[1/6] cargo check (workspace)..."
if [ -f "Cargo.toml" ]; then
  cargo check --workspace
  echo "OK - workspace compiles"
else
  echo "SKIP - workspace not yet initialised (pre-MAR-001)"
fi

echo "[2/6] cargo fmt check..."
if [ -f "Cargo.toml" ]; then
  cargo fmt --all -- --check
  echo "OK - formatting clean"
else
  echo "SKIP - workspace not yet initialised"
fi

echo "[3/6] cargo clippy..."
if [ -f "Cargo.toml" ]; then
  cargo clippy --workspace --all-targets -- -D warnings
  echo "OK - clippy clean"
else
  echo "SKIP - workspace not yet initialised"
fi

echo "[4/6] cargo test..."
if [ -f "Cargo.toml" ]; then
  cargo test --workspace
  echo "OK - tests pass"
else
  echo "SKIP - workspace not yet initialised"
fi

echo "[5/6] web typecheck + lint..."
if [ -d "web" ] && [ -f "web/package.json" ]; then
  ( cd web && pnpm run typecheck && pnpm run lint )
  echo "OK - web typecheck + lint clean"
else
  echo "SKIP - web/ not present (MAR-074 not scaffolded)"
fi

echo "[6/6] web test + build..."
if [ -d "web" ] && [ -f "web/package.json" ]; then
  ( cd web && pnpm run test && pnpm run build )
  echo "OK - web tests pass + production build succeeds"
else
  echo "SKIP - web/ not present (MAR-074 not scaffolded)"
fi

echo ""
echo "All checks passed."
echo ""
