#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

hits="$(find crates -type d \( -name utils -o -name helpers -o -name common \) | grep -v target || true)"
[ -z "$hits" ] || fail "utils/helpers/common modules are banned:$'\n'$hits"
hits="$(grep -rnE 'pub use mariner_[a-z_]+ as ' crates --include='*.rs' || true)"
[ -z "$hits" ] || fail "crate aliases are banned:$'\n'$hits"

python3 - <<'PY'
import re, sys
from pathlib import Path

TRIGGER = 1000
allow = {}
for line in Path("scripts/adr/module-size-allowlist.txt").read_text().splitlines():
    if not line.strip() or line.startswith("#"):
        continue
    path, _, reason = line.partition(":")
    allow[path.strip()] = reason.strip()

def non_test_lines(path: Path) -> int:
    lines = path.read_text().splitlines()
    for i, line in enumerate(lines):
        if re.match(r"\s*#!?\[cfg\(test\)\]", line):
            return i
    return len(lines)

found = {}
for path in sorted(Path("crates").rglob("*.rs")):
    if path.name in {"tests.rs", "test_support.rs"} or "/tests/" in path.as_posix():
        continue
    found[path.as_posix()] = non_test_lines(path)

errors = []
for path, count in found.items():
    if count > TRIGGER and path not in allow:
        errors.append(f"{path}: {count} non-test lines exceeds the {TRIGGER}-line trigger (ADR-075)")
for path in allow:
    if path not in found:
        errors.append(f"module-size allowlist entry is missing: {path}")
    elif found[path] <= TRIGGER:
        errors.append(f"module-size allowlist entry is now below the trigger; remove it: {path}")

if errors:
    for error in errors:
        print("ERROR: " + error, file=sys.stderr)
    sys.exit(1)
print(f"OK - no new God modules ({len(allow)} registered refactor targets)")
PY
