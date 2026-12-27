#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

python3 - <<'PY'
import re, sys
from pathlib import Path

allow = {
    line.strip()
    for line in Path("scripts/adr/cascade-allowlist.txt").read_text().splitlines()
    if line.strip() and not line.startswith("#")
}
decision = Path(".agents/decisions/074-data-lifecycle-restrict-by-default.md").read_text()
registry = decision.partition("\n## Cascade registry\n")[2].partition("\n## ")[0]
documented = set(re.findall(r"`(\w+\.\w+)`", registry))
if documented != allow:
    for entry in sorted(allow - documented):
        print(f"ERROR: missing ADR-074 cascade documentation: {entry}", file=sys.stderr)
    for entry in sorted(documented - allow):
        print(f"ERROR: stale ADR-074 cascade documentation: {entry}", file=sys.stderr)
    sys.exit(1)
found = set()
for path in sorted(Path("migrations").glob("*.sql")):
    sql = path.read_text()
    for match in re.finditer(
        r"CREATE\s+TABLE(?:\s+IF\s+NOT\s+EXISTS)?\s+(\w+)\s*\((.*?)\)\s*(?:WITHOUT\s+ROWID\s*)?;",
        sql,
        re.S | re.I,
    ):
        table, body = match.group(1), match.group(2)
        for line in body.splitlines():
            if re.search(r"ON\s+DELETE\s+CASCADE", line, re.I):
                column = re.match(r"\s*(\w+)\s", line)
                if column:
                    found.add(f"{table}.{column.group(1)}")
unknown = sorted(found - allow)
stale = sorted(allow - found)
if unknown:
    for entry in unknown:
        print(f"ERROR: {entry} uses ON DELETE CASCADE but is not in scripts/adr/cascade-allowlist.txt", file=sys.stderr)
    sys.exit(1)
if stale:
    for entry in stale:
        print(f"ERROR: stale cascade allowlist entry: {entry}", file=sys.stderr)
    sys.exit(1)
print(f"OK - {len(found)} named cascade exceptions, RESTRICT by default")
PY
