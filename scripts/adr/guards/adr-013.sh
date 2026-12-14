#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file scripts/verify/rust-test.sh
require_file scripts/verify/web-test.sh
require_file scripts/verify/rust-coverage.sh
require_file scripts/verify/web-coverage.sh
grep -q 'cargo test' scripts/verify/rust-test.sh || fail "the Rust test gate is not wired into verify"
grep -q 'pnpm run test' scripts/verify/web-test.sh || fail "the web test gate is not wired into verify"

# CI uses the coverage gates as the single test run for each language; the
# coverage command executes the same suite and enforces the floors.
grep -q 'scripts/verify/rust-coverage.sh' .github/workflows/ci.yml || fail "CI does not run the Rust tests + coverage gate"
grep -q 'scripts/verify/web-coverage.sh' .github/workflows/ci.yml || fail "CI does not run the web tests + coverage gate"

python3 - <<'PY'
import re, sys
from pathlib import Path

errors = []
rust = Path("scripts/verify/rust-coverage.sh").read_text()
floors = {"regions": 84, "functions": 77, "lines": 85}
for key, floor in floors.items():
    match = re.search(rf"--fail-under-{key}\s+(\d+)", rust)
    if not match:
        errors.append(f"rust-coverage.sh is missing --fail-under-{key}")
    elif int(match.group(1)) < floor:
        errors.append(f"rust-coverage.sh {key} floor dropped below {floor}")

web = Path("web/vite.config.ts").read_text()
block = re.search(r"thresholds:\s*\{(.*?)\}", web, re.S)
if not block:
    errors.append("web/vite.config.ts has no coverage thresholds")
else:
    # Web floors were recalibrated for Vitest 4's AST-aware V8 remapping
    # (ADR-013 amendment, 2026-12-14).
    for key, floor in {"lines": 82, "statements": 80, "branches": 73, "functions": 75}.items():
        match = re.search(rf"{key}:\s*(\d+)", block.group(1))
        if not match:
            errors.append(f"web coverage is missing the `{key}` floor")
        elif int(match.group(1)) < floor:
            errors.append(f"web coverage {key} floor dropped below {floor}")

if errors:
    for error in errors:
        print("ERROR: " + error, file=sys.stderr)
    sys.exit(1)
print("OK - tests + coverage are one gate per language; floors are non-zero")
PY
