#!/bin/bash
set -e

echo ""
echo "=== Mariner Agent Run ==="
echo ""

echo "[Setup] Pulling latest..."
git pull origin main

echo "[Setup] Building workspace..."
cargo build --workspace

echo "[Setup] Pre-flight check..."
if ! cargo check --workspace; then
  echo ""
  echo "FAIL - repo has existing compile errors, fix before starting the agent"
  exit 1
fi
echo "OK - clean starting state"

echo ""
echo "Active work lives in the project tracker (project MAR):"
echo "  https://example.invalid"
echo ""

echo "NOTE: The agent should be pointed at DeepSeek with model"
echo  "'deepseek-v4-flash' (routine) or 'deepseek-v4-pro' (architectural)"
echo "— see .agents/decisions/010-model-provider.md. Open the active issue in"
echo "the project tracker and drive the agent there."
echo ""
echo "When the agent finishes:"
echo "  1. Run:    bash scripts/verify.sh"
echo "  2. Run:    bash scripts/critic.sh      (second opinion via DeepSeek)"
echo "  3. Commit: git add -A && git commit -m 'feat: MAR-00X description'"
echo ""
