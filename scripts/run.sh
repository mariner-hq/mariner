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
echo "Current active task:"
echo "---"
sed -n '/## Active/,/^## Backlog/p' .agent/tasks.md | head -40
echo "---"
echo ""

echo "NOTE: Zed does not currently expose a stable, public headless CLI for"
echo "driving its built-in Agent Panel per task (unlike 'codex exec' or"
echo "'claude -p'). Open Zed now, confirm the Agent Panel is pointed at"
echo "DeepSeek (.zed/settings.json, see .agent/decisions.md ADR-010), paste"
echo "the active task above into the Agent Panel, and drive it there."
echo "Re-check zed.dev/docs periodically in case a headless agent CLI ships"
echo "— update this script and AGENTS.md if it does."
echo ""
echo "When the agent finishes:"
echo "  1. Run:    bash scripts/verify.sh"
echo "  2. Run:    bash scripts/critic.sh      (second opinion via DeepSeek)"
echo "  3. Commit: git add -A && git commit -m 'feat: MAR-00X description'"
echo ""
