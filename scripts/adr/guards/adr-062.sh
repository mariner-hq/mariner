#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file Cargo.lock
require_file web/pnpm-lock.yaml

python3 - <<'PY'
import json, re, sys
from pathlib import Path

def registry(path):
    return {
        line.split(":", 1)[0].strip()
        for line in Path(path).read_text().splitlines()
        if line.strip() and not line.startswith("#")
    }

cargo = Path("Cargo.toml").read_text()
section = cargo.split("[workspace.dependencies]", 1)[1].split("\n[", 1)[0]
rust = {
    m.group(1)
    for line in section.splitlines()
    if (m := re.match(r"([A-Za-z0-9_-]+)\s*=", line))
}
pkg = json.loads(Path("web/package.json").read_text())
web = set(pkg.get("dependencies", {})) | set(pkg.get("devDependencies", {}))

errors = []
for label, actual, reg in (
    ("rust", rust, registry("scripts/adr/rust-deps.txt")),
    ("web", web, registry("scripts/adr/web-deps.txt")),
):
    for name in sorted(actual - reg):
        errors.append(f"{label} dependency `{name}` is not in scripts/adr/{'rust' if label == 'rust' else 'web'}-deps.txt")
    for name in sorted(reg - actual):
        errors.append(f"stale {label} dependency registration: `{name}`")
if errors:
    for e in errors:
        print("ERROR: " + e, file=sys.stderr)
    sys.exit(1)
print(f"OK - {len(rust)} rust + {len(web)} web dependencies registered")
PY
