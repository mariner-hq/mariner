#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"
python3 scripts/adr/adr.py check
bash scripts/adr/run-guards.sh
