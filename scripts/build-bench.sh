#!/usr/bin/env bash
set -euo pipefail

# ──────────────────────────────────────────────────────────────────────────────
# build-bench.sh — Build the mariner-bench binary for deployment to remote machines.
#
# Usage:
#   bash scripts/build-bench.sh                        → release build in target/release/
#   bash scripts/build-bench.sh /path/to/output/mariner-bench  → build + copy
#
# After building, copy the binary to your NAS (or any remote machine) and run it.
# ──────────────────────────────────────────────────────────────────────────────

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

cd "$PROJECT_ROOT"

echo "  [build-bench] Building mariner-bench binary (release)..."
echo "  [build-bench] Workspace root: $PROJECT_ROOT"
echo ""

cargo build --release --bin mariner-bench

BINARY="$PROJECT_ROOT/target/release/mariner-bench"
echo ""
echo "  [build-bench] ✓ Build complete."
echo "  [build-bench]   Binary:  $BINARY"
echo "  [build-bench]   Size:    $(du -h "$BINARY" | cut -f1)"

# If the user passed a destination path, copy there.
if [ $# -ge 1 ]; then
    DEST="$1"
    mkdir -p "$(dirname "$DEST")"
    cp "$BINARY" "$DEST"
    echo "  [build-bench]   Copied:  $DEST"
fi

echo ""
echo "  ── Deployment ─────────────────────────────────────────────────────────"
echo "  Copy to your remote machine, e.g."
echo ""
echo "    scp $BINARY user@host:/path/to/tools/mariner-bench"
echo ""
echo "  Then on the remote machine:"
echo ""
echo "    ./mariner-bench --movies /path/to/Movies --tv /path/to/TV_Shows \\"
echo "                    -d ./bench-results.db"
echo ""
echo "  For first-run (full insert) and second-run (change detection test)."
echo "  ────────────────────────────────────────────────────────────────────────"
