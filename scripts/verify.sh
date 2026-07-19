#!/bin/bash
set -e

echo ""
echo "=== Mariner verification ==="
echo ""

echo "[1/4] cargo check (workspace)..."
if [ -f "Cargo.toml" ]; then
  cargo check --workspace
  echo "OK - workspace compiles"
else
  echo "SKIP - workspace not yet initialised (pre-MAR-001)"
fi

echo "[2/4] cargo fmt check..."
if [ -f "Cargo.toml" ]; then
  cargo fmt --all -- --check
  echo "OK - formatting clean"
else
  echo "SKIP - workspace not yet initialised"
fi

echo "[3/4] cargo clippy..."
if [ -f "Cargo.toml" ]; then
  cargo clippy --workspace --all-targets -- -D warnings
  echo "OK - clippy clean"
else
  echo "SKIP - workspace not yet initialised"
fi

echo "[4/4] cargo test..."
if [ -f "Cargo.toml" ]; then
  cargo test --workspace
  echo "OK - tests pass"
else
  echo "SKIP - workspace not yet initialised"
fi

echo ""
echo "All checks passed."
echo ""
